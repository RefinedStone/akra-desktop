import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { PLATFORM_CONFIGS } from "../lib/platform.js";
import { archiveName } from "../scripts/native-release/contract.mjs";
import { sealNativePayload, selectNativePayloads, stageNativePayloads } from "../scripts/native-release-payloads.mjs";

const targets = PLATFORM_CONFIGS.map(({ targetTriple }) => targetTriple);
const context = { sourceSha: "a".repeat(40), tag: "v1.3.6", runId: "3102", attempt: 3 };
const artifactDigest = `sha256:${"b".repeat(64)}`;
const name = (target, attempt) => `native-release-${target}-attempt-${attempt}`;

function job(target, attempt, id, extra = {}) {
  return { name: `Build ${target}`, run_attempt: attempt, id, run_id: 3102, head_sha: context.sourceSha,
    status: "completed", conclusion: "success", runner_id: id + 500,
    started_at: "2026-12-11T02:40:38Z", completed_at: "2026-12-11T02:40:45Z",
    steps: [{ name: "Upload release payload", status: "completed", conclusion: "success",
      started_at: "2026-12-11T02:40:42Z", completed_at: "2026-12-11T02:40:43Z" }],
    ...extra };
}

function artifact(target, attempt, id, extra = {}) {
  return { name: name(target, attempt), id, digest: artifactDigest, expired: false, ...extra };
}

function apiData() {
  return {
    jobs: [{ jobs: [job(targets[0], 1, 1), job(targets[1], 1, 2), job(targets[2], 1, 3)] },
      { jobs: [job(targets[2], 2, 4)] }],
    artifacts: [{ artifacts: [artifact(targets[0], 1, 40), artifact(targets[1], 1, 41),
      artifact(targets[2], 1, 42), artifact(targets[2], 2, 43)] }],
  };
}

test("a publisher retry selects IDs from the current run and each latest successful build", () => {
  const { jobs, artifacts } = apiData();
  const selected = selectNativePayloads(jobs, artifacts, context);
  assert.deepEqual(selected.map(({ attempt, jobId, artifactId }) => [attempt, jobId, artifactId]),
    [[1, 1, 40], [1, 2, 41], [2, 4, 43]]);
});

test("copied successful job rows resolve to the attempt and ID that actually uploaded", () => {
  const { jobs, artifacts } = apiData();
  jobs[1].jobs.push(
    { ...jobs[0].jobs[0], run_attempt: 2, id: 5 },
    { ...jobs[0].jobs[1], run_attempt: 2, id: 6 },
    { ...jobs[0].jobs[0], run_attempt: 3, id: 7 },
    { ...jobs[1].jobs[0], run_attempt: 3, id: 8 },
  );
  assert.deepEqual(selectNativePayloads(jobs, artifacts, context).map(({ attempt, jobId, artifactId }) =>
    [attempt, jobId, artifactId]), [[1, 1, 40], [1, 2, 41], [2, 4, 43]]);
});

test("a failed or misbound newest producer cannot fall back to its old artifact", () => {
  for (const change of [{ conclusion: "failure" }, { run_id: 999 }, { head_sha: "c".repeat(40) }, { run_attempt: 4 },
    { steps: [] }]) {
    const { jobs, artifacts } = apiData();
    Object.assign(jobs[1].jobs[0], change);
    assert.throws(() => selectNativePayloads(jobs, artifacts, context), /native producer/);
  }
  const { jobs, artifacts } = apiData();
  jobs[1].jobs.push(job(targets[2], 2, 5));
  assert.throws(() => selectNativePayloads(jobs, artifacts, context), /native producer/);
});

test("a missing, expired or ambiguous selected artifact fails closed", () => {
  for (const change of [
    (rows) => rows.pop(),
    (rows) => { rows[3].expired = true; },
    (rows) => rows.push(artifact(targets[2], 2, 44)),
    (rows) => { rows[3].id = rows[0].id; },
    (rows) => { rows[3].digest = null; },
  ]) {
    const { jobs, artifacts } = apiData();
    change(artifacts[0].artifacts);
    assert.throws(() => selectNativePayloads(jobs, artifacts, context), /artifact/i);
  }
});

function payloadFixture(t) {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), "akra-release-payloads-"));
  t.after(() => fs.rmSync(folder, { recursive: true, force: true }));
  const input = path.join(folder, "in");
  const output = path.join(folder, "out");
  fs.mkdirSync(input);
  const { jobs, artifacts } = apiData();
  const selection = selectNativePayloads(jobs, artifacts, context);
  const archives = selection.map(({ target, attempt }) => {
    const directory = path.join(input, name(target, attempt));
    fs.mkdirSync(directory);
    const file = archiveName(context.tag, target);
    const archive = path.join(directory, file);
    const bytes = Buffer.from(`verified fixture for ${target}`);
    fs.writeFileSync(archive, bytes);
    fs.writeFileSync(`${archive}.sha256`, `${createHash("sha256").update(bytes).digest("hex")}  ${file}\n`);
    sealNativePayload(target, archive, { ...context, attempt });
    return archive;
  });
  return { input, output, selection, archives };
}

test("staging preserves the selected bytes and keeps internal receipts out of public assets", (t) => {
  const { input, output, selection, archives } = payloadFixture(t);
  stageNativePayloads(input, output, selection, context);
  const names = archives.flatMap((archive) => [archive, `${archive}.sha256`]);
  assert.deepEqual(fs.readdirSync(output).sort(), names.map((file) => path.basename(file)).sort());
  for (const file of names) assert.deepEqual(fs.readFileSync(path.join(output, path.basename(file))), fs.readFileSync(file));
});

test("GitHub selection output is accepted by the staging command", (t) => {
  const { input, output, selection } = payloadFixture(t);
  const fixture = path.dirname(input);
  const githubOutput = path.join(fixture, "github-output");
  const { jobs, artifacts } = apiData();
  const jobsFile = path.join(fixture, "jobs.json");
  const artifactsFile = path.join(fixture, "artifacts.json");
  fs.writeFileSync(jobsFile, JSON.stringify(jobs));
  fs.writeFileSync(artifactsFile, JSON.stringify(artifacts));
  const script = fileURLToPath(new URL("../scripts/native-release-payloads.mjs", import.meta.url));
  const env = { ...process.env, GITHUB_SHA: context.sourceSha, GITHUB_REF: `refs/tags/${context.tag}`,
    GITHUB_REF_NAME: context.tag, GITHUB_RUN_ID: context.runId, GITHUB_RUN_ATTEMPT: String(context.attempt),
    GITHUB_OUTPUT: githubOutput };
  execFileSync(process.execPath, [script, "select", jobsFile, artifactsFile], { env });
  const [ids, selected] = fs.readFileSync(githubOutput, "utf8").trim().split("\n");
  assert.equal(ids, "ids=40,41,43");
  assert.deepEqual(JSON.parse(selected.slice("selection=".length)), selection);
  execFileSync(process.execPath, [script, "stage", input, output], {
    env: { ...env, NATIVE_RELEASE_SELECTION: selected.slice("selection=".length) },
  });
  assert.equal(fs.readdirSync(output).length, 6);
});

test("modified bytes, a cross-attempt receipt and unexpected files cannot reach staging", async (t) => {
  for (const [label, change] of [
    ["one changed archive byte", (archive) => {
      const bytes = fs.readFileSync(archive);
      bytes[0] ^= 1;
      fs.writeFileSync(archive, bytes);
    }],
    ["checksum bytes changed with unchanged archive", (archive) => {
      const file = `${archive}.sha256`;
      fs.writeFileSync(file, fs.readFileSync(file, "utf8").trimEnd());
    }],
    ["receipt came from another attempt", (archive) => {
      const receiptPath = `${archive}.receipt.json`;
      const receipt = JSON.parse(fs.readFileSync(receiptPath));
      fs.writeFileSync(receiptPath, JSON.stringify({ ...receipt, attempt: 3 }));
    }],
    ["additional artifact content", (archive) => fs.writeFileSync(path.join(path.dirname(archive), "unexpected"), "fixture")],
  ]) {
    await t.test(label, (subtest) => {
      const { input, output, selection, archives } = payloadFixture(subtest);
      change(archives.at(-1));
      assert.throws(() => stageNativePayloads(input, output, selection, context));
      assert.equal(fs.existsSync(output), false);
    });
  }
});
