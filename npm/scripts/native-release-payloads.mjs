import { createHash } from "node:crypto";
import { appendFileSync, copyFileSync, constants, lstatSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { PLATFORM_CONFIGS } from "../lib/platform.js";
import { buildBundleContract } from "./native-release/contract.mjs";
import { parseChecksum, readBoundedRegularFile, sha256File } from "./native-release/files.mjs";

const targets = PLATFORM_CONFIGS.map(({ targetTriple }) => targetTriple);
const fullSha = /^[0-9a-f]{40}$/;
const sha256 = /^[0-9a-f]{64}$/;
const artifactSha256 = /^sha256:[0-9a-f]{64}$/;
const positiveInteger = (value) => Number.isSafeInteger(value) && value > 0;
const artifactName = (target, attempt) => `native-release-${target}-attempt-${attempt}`;

function contextFromEnvironment(env) {
  const { GITHUB_SHA: sourceSha, GITHUB_REF: ref, GITHUB_REF_NAME: tag, GITHUB_RUN_ID: runId } = env;
  const attempt = Number(env.GITHUB_RUN_ATTEMPT);
  if (!fullSha.test(sourceSha ?? "") || !/^v[0-9][0-9A-Za-z.+-]*$/.test(tag ?? "") ||
      ref !== `refs/tags/${tag}` || !/^[1-9][0-9]*$/.test(runId ?? "") || !positiveInteger(attempt)) {
    throw new Error("Missing or invalid native release run identity");
  }
  return { sourceSha, tag, runId, attempt };
}

function payloadNames(context, target) {
  const archive = `${buildBundleContract(context.tag, target).expectedRoot}.tar.gz`;
  return { archive, checksum: `${archive}.sha256`, receipt: `${archive}.receipt.json` };
}

function fileDigests(directory, names) {
  const archiveSha256 = sha256File(path.join(directory, names.archive)).toString("hex");
  const checksumPath = path.join(directory, names.checksum);
  const checksum = readBoundedRegularFile(checksumPath, "release checksum", 512);
  if (parseChecksum(checksumPath, names.archive).toString("hex") !== archiveSha256) {
    throw new Error(`Release checksum does not match ${names.archive}`);
  }
  return { archiveSha256, checksumSha256: createHash("sha256").update(checksum).digest("hex") };
}

export function sealNativePayload(target, archivePath, context) {
  const names = payloadNames(context, target);
  if (path.basename(archivePath) !== names.archive) throw new Error("Unexpected native release archive name");
  const directory = path.dirname(archivePath);
  const receipt = { schemaVersion: 1, ...context, target, ...fileDigests(directory, names) };
  writeFileSync(path.join(directory, names.receipt), JSON.stringify(receipt) + "\n", { flag: "wx" });
}

function uploadExecution(job) {
  if (job.status !== "completed" || job.conclusion !== "success" || !positiveInteger(job.runner_id)) return null;
  const uploads = (job.steps ?? []).filter((step) => step.name === "Upload release payload");
  const upload = uploads[0];
  if (uploads.length !== 1 || upload.status !== "completed" || upload.conclusion !== "success") return null;
  const times = [job.started_at, job.completed_at, upload.started_at, upload.completed_at];
  if (times.some((time) => typeof time !== "string" || !Number.isFinite(Date.parse(time)))) return null;
  return JSON.stringify([job.runner_id, ...times]);
}

export function selectNativePayloads(jobPages, artifactPages, context) {
  const jobs = jobPages.flatMap((page) => page.jobs);
  const artifacts = artifactPages.flatMap((page) => page.artifacts);
  const selected = targets.map((target) => {
    const producers = jobs.filter((job) => job?.name === `Build ${target}`);
    if (!producers.length || new Set(producers.map((job) => job.run_attempt)).size !== producers.length ||
        producers.some((job) => String(job.run_id) !== context.runId ||
        job.head_sha !== context.sourceSha || !positiveInteger(job.run_attempt) ||
        job.run_attempt > context.attempt || !positiveInteger(job.id))) {
      throw new Error(`No valid native producer identity for ${target}`);
    }
    producers.sort((left, right) => left.run_attempt - right.run_attempt);
    const execution = uploadExecution(producers.at(-1));
    if (execution === null) {
      throw new Error(`The latest native producer for ${target} did not succeed`);
    }
    // GitHub copies reused jobs into later attempts with new job IDs but unchanged execution details.
    const producer = producers.find((job) => uploadExecution(job) === execution);
    const attempt = producer.run_attempt;
    const name = artifactName(target, attempt);
    const matches = artifacts.filter((artifact) => artifact?.name === name);
    const artifact = matches[0];
    if (matches.length !== 1 || artifact.expired !== false || !positiveInteger(artifact.id) ||
        !artifactSha256.test(artifact.digest ?? "")) {
      throw new Error(`Expected one unexpired immutable artifact for ${name}`);
    }
    return { target, attempt, jobId: producer.id, artifactId: artifact.id, artifactDigest: artifact.digest };
  });
  if (new Set(selected.map(({ artifactId }) => artifactId)).size !== targets.length) {
    throw new Error("Native release targets selected duplicate artifact IDs");
  }
  return selected;
}

function requireEntries(directory, expected) {
  if (!lstatSync(directory).isDirectory()) throw new Error("Native payload location must be a real directory");
  const actual = readdirSync(directory).sort();
  if (JSON.stringify(actual) !== JSON.stringify([...expected].sort())) {
    throw new Error("Native payload has missing or unexpected entries");
  }
}

export function stageNativePayloads(input, output, selection, context) {
  if (!Array.isArray(selection) || selection.length !== targets.length ||
      selection.some((entry, index) => entry?.target !== targets[index] ||
        !positiveInteger(entry.attempt) || entry.attempt > context.attempt ||
        !positiveInteger(entry.jobId) || !positiveInteger(entry.artifactId) ||
        !artifactSha256.test(entry.artifactDigest ?? "")) ||
      new Set(selection.map(({ artifactId }) => artifactId)).size !== targets.length) {
    throw new Error("Invalid native release artifact selection");
  }
  requireEntries(input, selection.map(({ target, attempt }) => artifactName(target, attempt)));
  const verified = selection.map(({ target, attempt }) => {
    const names = payloadNames(context, target);
    const directory = path.join(input, artifactName(target, attempt));
    requireEntries(directory, Object.values(names));
    const receipt = JSON.parse(readBoundedRegularFile(path.join(directory, names.receipt), "native release receipt", 4096));
    if (receipt?.schemaVersion !== 1 || receipt.runId !== context.runId || receipt.sourceSha !== context.sourceSha ||
        receipt.tag !== context.tag || receipt.target !== target || receipt.attempt !== attempt ||
        !sha256.test(receipt.archiveSha256 ?? "") || !sha256.test(receipt.checksumSha256 ?? "")) {
      throw new Error(`Native release receipt does not match the selected producer for ${target}`);
    }
    const digests = fileDigests(directory, names);
    if (digests.archiveSha256 !== receipt.archiveSha256 || digests.checksumSha256 !== receipt.checksumSha256) {
      throw new Error(`Native release payload digest does not match its receipt for ${target}`);
    }
    return { directory, files: [names.archive, names.checksum] };
  });
  mkdirSync(output);
  for (const { directory, files } of verified) {
    for (const file of files) copyFileSync(path.join(directory, file), path.join(output, file), constants.COPYFILE_EXCL);
  }
}

function main([command, first, second], env = process.env) {
  const context = contextFromEnvironment(env);
  if (!first || !second) throw new Error("Native release payload command requires two arguments");
  if (command === "seal") {
    sealNativePayload(first, second, context);
  } else if (command === "select") {
    const selection = selectNativePayloads(JSON.parse(readFileSync(first)), JSON.parse(readFileSync(second)), context);
    appendFileSync(env.GITHUB_OUTPUT, `ids=${selection.map(({ artifactId }) => artifactId).join(",")}\nselection=${JSON.stringify(selection)}\n`);
    console.log(JSON.stringify(selection));
  } else if (command === "stage") {
    stageNativePayloads(first, second, JSON.parse(env.NATIVE_RELEASE_SELECTION), context);
  } else {
    throw new Error("Unknown native release payload command");
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  main(process.argv.slice(2));
}
