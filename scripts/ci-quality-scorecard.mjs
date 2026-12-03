#!/usr/bin/env node
// OpenSSF Scorecard, advisory and weekly (#3104). Runs the pinned Scorecard CLI through the common quality
// contract (ci-quality-bench.mjs): checksum-pinned binary, read-only token, separate execution/findings/coverage.
// The score is a report, never a gate: a low score does not fail the job. Results are not published.
import { appendFileSync, mkdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { PassThrough } from "node:stream";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath, pathToFileURL } from "node:url";
import { installArchive, policyDigest, prefixLines, runTool, validatePolicy } from "./ci-quality-bench.mjs";

const DEFAULT_POLICY = join(dirname(fileURLToPath(import.meta.url)), "ci-quality-policy.json");
// The checks of Scorecard v5.6.0. A check that is missing from the result leaves coverage "partial".
export const EXPECTED_CHECKS = ["Binary-Artifacts", "Branch-Protection", "CI-Tests", "CII-Best-Practices", "Code-Review",
  "Contributors", "Dangerous-Workflow", "Dependency-Update-Tool", "Fuzzing", "License", "Maintained", "Packaging",
  "Pinned-Dependencies", "SAST", "Security-Policy", "Signed-Releases", "Token-Permissions", "Vulnerabilities"];
// Checks that point at a risk this repository can act on (#3104). Others are reported, not tracked.
export const ACTIONABLE = ["Dangerous-Workflow", "Pinned-Dependencies", "Token-Permissions", "Branch-Protection",
  "Security-Policy", "SAST", "Dependency-Update-Tool"];
// Errors worth one more try after a pause. Anything else fails at once.
const RETRYABLE = /rate limit|status code 403|status code 429|secondary rate|timeout|connection reset/i;

const findTool = (policy) => {
  const tool = policy.tools.find((entry) => entry.id === "scorecard");
  if (!tool) throw new Error("the policy has no scorecard entry");
  return tool;
};

/** Tool environment: PATH and HOME only, plus the read-only workflow token. No other secret reaches the CLI. */
export function toolEnvironment(environment = process.env) {
  const copy = { PATH: environment.PATH, HOME: environment.HOME };
  if (environment.GITHUB_TOKEN) copy.GITHUB_AUTH_TOKEN = environment.GITHUB_TOKEN;
  return copy;
}

export async function install(policy, directory, options) {
  const tool = findTool(policy);
  if (tool.mode === "disabled") return null;
  if (!tool.download) throw new Error("scorecard needs a download entry");
  return installArchive({ url: tool.download, pin: tool.pin, binary: "scorecard" }, directory, options);
}

const collector = () => {
  const stream = new PassThrough();
  const chunks = [];
  stream.on("data", (chunk) => chunks.push(chunk));
  return { stream, text: () => Buffer.concat(chunks).toString() };
};

const isCheck = (check) => check && typeof check.name === "string" && check.name !== "" && Number.isInteger(check.score)
  && check.score >= -1 && check.score <= 10 && typeof check.reason === "string";
// Whole-scan deadline. The job has 10 minutes; checkout, node, install, the failure record and the artifact
// upload need the rest. No attempt starts or runs past this deadline.
export const SCAN_DEADLINE_SECONDS = 420;
// A retry that cannot get at least this much time is not started.
const MINIMUM_ATTEMPT_SECONDS = 30;

/**
 * Turns Scorecard JSON into findings. Score -1 means "inconclusive" (for example, the token cannot read
 * rulesets): it is kept as unknown and never read as 0 or as a pass. Missing checks leave coverage partial.
 */
export function evaluate(result, repository) {
  if (!result || typeof result !== "object" || !Array.isArray(result.checks) || !result.checks.every(isCheck)
    || !Number.isFinite(result.score) || result.score < -1 || result.score > 10 || typeof result.repo?.commit !== "string") {
    throw new Error("scorecard output has an unexpected shape");
  }
  // The result must be about the repository that was asked for.
  if (result.repo.name !== `github.com/${repository}`) throw new Error("scorecard result is for another repository");
  // A full commit SHA, or the explicit upstream "unknown" (then coverage cannot be complete).
  if (!/^[0-9a-f]{40}$/.test(result.repo.commit) && result.repo.commit !== "unknown") {
    throw new Error("scorecard result has an invalid commit");
  }
  const names = result.checks.map((check) => check.name);
  if (new Set(names).size !== names.length) throw new Error("scorecard result has duplicate checks");
  const checks = Object.fromEntries(result.checks.map((check) => [check.name, { score: check.score, reason: check.reason }]));
  const inconclusive = result.checks.filter((check) => check.score === -1).map((check) => check.name).sort();
  const missing = EXPECTED_CHECKS.filter((name) => !checks[name]);
  const actionable = result.checks.filter((check) => ACTIONABLE.includes(check.name) && check.score >= 0 && check.score < 10)
    .map((check) => ({ check: check.name, score: check.score, reason: check.reason }));
  const belowMaximum = result.checks.filter((check) => check.score >= 0 && check.score < 10).length;
  return {
    findings: belowMaximum > 0 ? "present" : "none",
    coverage: inconclusive.length || missing.length || result.repo.commit === "unknown" ? "partial" : "complete",
    score: result.score, evaluatedCommit: result.repo.commit, scorecardVersion: result.scorecard?.version ?? null,
    checks, inconclusive, missing, actionable,
  };
}

/** Runs Scorecard against github.com/<repository> and returns a run record. */
export async function scan(policy, binary, repository, {
  runToolImpl = runTool, write = (line) => console.log(line), environment = process.env, retries = 2, retryDelayMs = 45_000,
  deadlineSeconds = SCAN_DEADLINE_SECONDS, now = () => performance.now(),
} = {}) {
  const tool = findTool(policy);
  const args = [`--repo=github.com/${repository}`, "--format=json", "--show-details"];
  const started = now();
  const left = () => deadlineSeconds - (now() - started) / 1000;
  const attemptSeconds = [];
  const timing = () => ({ attempts: attemptSeconds.length, attemptSeconds, totalSeconds: (now() - started) / 1000, repository });
  let record;
  for (;;) {
    const out = collector();
    const err = collector();
    // Each attempt gets the policy timeout, cut to the time left before the deadline.
    const timeoutSeconds = Math.max(1, Math.min(tool.timeoutSeconds, Math.floor(left())));
    record = await runToolImpl({ ...tool, timeoutSeconds }, binary, args,
      { stdout: out.stream, stderr: err.stream, env: toolEnvironment(environment) });
    attemptSeconds.push(record.seconds ?? 0);
    prefixLines(err.text(), "scorecard stderr: ", write);
    if (record.execution === "completed") {
      try {
        return { ...record, ...evaluate(JSON.parse(out.text()), repository), ...timing() };
      } catch (error) {
        return { ...record, execution: "failed", findings: "unknown", coverage: "unknown", ...timing(),
          error: error instanceof SyntaxError ? "scorecard output is not JSON" : error.message };
      }
    }
    if (record.execution !== "failed" || attemptSeconds.length > retries || !RETRYABLE.test(err.text())) break;
    if (left() - retryDelayMs / 1000 < MINIMUM_ATTEMPT_SECONDS) {
      write("scorecard: retryable API error, but no time is left before the scan deadline");
      break;
    }
    write(`scorecard: retryable API error, attempt ${attemptSeconds.length} of ${retries + 1}; waiting ${retryDelayMs / 1000} s`);
    await sleep(retryDelayMs);
  }
  // An API error, timeout or rate limit is a tool failure: never a score of 0, never a pass.
  return { ...record, findings: "unknown", coverage: "unknown", ...timing() };
}

/** One Markdown table cell or list value from an external string: one line, no column separator. */
const cell = (value) => String(value).replace(/\r\n|\r|\n/g, " ").replaceAll("|", "\\|");

export function summary(tool, record) {
  const rows = Object.entries(record.checks ?? {}).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
    .map(([name, check]) => `| ${cell(name)} | ${check.score === -1 ? "?" : check.score} | ${cell(check.reason)} |`);
  return [`### OpenSSF Scorecard ${tool.version} (${tool.mode}, not published)`, "",
    `- execution: ${record.execution}, findings: ${record.findings}, coverage: ${record.coverage}`,
    `- score: ${record.score ?? "-"} (report only, never a gate); evaluated commit: ${record.evaluatedCommit ?? "-"}`,
    `- time: ${(record.totalSeconds ?? 0).toFixed(1)} s in ${record.attempts ?? 0} attempt(s) (${(record.attemptSeconds ?? []).map((value) => value.toFixed(1)).join(", ") || "-"})`,
    `- actionable: ${(record.actionable ?? []).map((entry) => `${cell(entry.check)} ${entry.score}`).join(", ") || "none"}`,
    `- inconclusive: ${(record.inconclusive ?? []).map(cell).join(", ") || "none"}; missing: ${(record.missing ?? []).join(", ") || "none"}`,
    ...(record.error ? [`- error: ${cell(record.error)}`] : []),
    ...(rows.length ? ["", "| check | score | reason |", "|---|---:|---|", ...rows] : []), ""].join("\n");
}

const loadPolicy = (path = process.env.AKRA_CI_QUALITY_POLICY || DEFAULT_POLICY) => validatePolicy(JSON.parse(readFileSync(path, "utf8")));

export async function main(args) {
  const [command, ...rest] = args;
  const policy = loadPolicy();
  const tool = findTool(policy);
  if (command === "mode") {
    console.log(tool.mode);
  } else if (command === "install") {
    if (!rest[0]) throw new Error("usage: install <directory>");
    console.log(await install(policy, rest[0]) ? "installed scorecard" : "scorecard is disabled; nothing installed");
  } else if (command === "scan") {
    const [binDirectory, repository] = rest;
    if (!binDirectory || !repository) throw new Error("usage: scan <bin-directory> <owner/name>");
    if (tool.mode === "disabled") { console.log("scorecard is disabled in the trusted policy"); return; }
    const record = { ...await scan(policy, join(resolve(binDirectory), "scorecard"), repository),
      policyDigest: policyDigest(policy), ref: process.env.GITHUB_REF, runId: process.env.GITHUB_RUN_ID,
      attempt: process.env.GITHUB_RUN_ATTEMPT };
    const results = process.env.AKRA_CI_QUALITY_RESULTS || "artifacts/ci-quality";
    mkdirSync(results, { recursive: true });
    appendFileSync(join(results, "runs.jsonl"), JSON.stringify(record) + "\n");
    const text = summary(tool, record);
    // Every log line gets a fixed prefix, so no external string can start a workflow command.
    prefixLines(text, "scorecard: ", (line) => console.log(line));
    if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, text + "\n");
    // A low score never fails the job (#3104). Only a tool failure does.
    process.exitCode = record.execution === "completed" ? 0 : 1;
  } else {
    throw new Error("usage: ci-quality-scorecard.mjs <mode|install|scan>");
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await main(process.argv.slice(2));
}
