import assert from "node:assert/strict";
import { test } from "node:test";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ACTIONABLE, EXPECTED_CHECKS, SCAN_DEADLINE_SECONDS, evaluate, install, scan, summary, toolEnvironment } from "./ci-quality-scorecard.mjs";

const policy = JSON.parse(readFileSync(new URL("./ci-quality-policy.json", import.meta.url), "utf8"));
const tool = policy.tools.find((entry) => entry.id === "scorecard");
const workflow = readFileSync(new URL("../.github/workflows/quality-scorecard.yml", import.meta.url), "utf8");

// Mocked Scorecard JSON (v5 shape). Every check at 10 unless overridden; -1 is "inconclusive".
const result = (scores = {}, { drop = [] } = {}) => ({
  date: "2026-12-03", repo: { name: "github.com/example/fixture", commit: "a".repeat(40) },
  scorecard: { version: "v5.6.0", commit: "b".repeat(40) }, score: 7.5, metadata: null,
  checks: EXPECTED_CHECKS.filter((name) => !drop.includes(name))
    .map((name) => ({ name, score: scores[name] ?? 10, reason: `${name} fixture reason`, details: null, documentation: {} })),
});
const fakeRun = (attempts) => {
  let call = 0;
  return async (entry, command, args, options) => {
    const { stdout = "", stderr = "", record = {} } = attempts[Math.min(call, attempts.length - 1)];
    call += 1;
    options.stdout.write(stdout);
    options.stderr.write(stderr);
    return { tool: entry.id, execution: "completed", findings: "none", coverage: "unverified", publish: "not-attempted",
      exitCode: 0, seconds: 1, args, options, calls: call, ...record };
  };
};
const REPO = "example/fixture";
const quiet = { write: () => {}, retryDelayMs: 0, environment: { PATH: "/bin", HOME: "/h", GITHUB_TOKEN: "t" } };

test("the policy pins the scorecard CLI by checksum and keeps it advisory and unpublished", () => {
  assert.equal(tool.mode, "advisory");
  assert.equal(tool.placement, "scheduled");
  assert.match(tool.pin, /^sha256:[0-9a-f]{64}$/);
  assert.match(tool.download, new RegExp(`/v${tool.version}/scorecard_${tool.version}_linux_amd64\\.tar\\.gz$`));
  assert.ok(!/publish_results:\s*true/.test(workflow));
});

test("the workflow is weekly or manual on the default branch only, read-only, with no PR trigger", () => {
  assert.match(workflow, /schedule:/);
  assert.match(workflow, /workflow_dispatch:/);
  assert.doesNotMatch(workflow, /pull_request/);
  assert.doesNotMatch(workflow, /:\s*write\b/);
  assert.doesNotMatch(workflow, /id-token/);
  assert.match(workflow, /default_branch/);
  assert.match(workflow, /timeout-minutes: 10/);
  for (const run of workflow.matchAll(/run: (.*)/g)) assert.doesNotMatch(run[1], /\$\{\{/);
});

test("the CLI gets only PATH, HOME and the workflow token", () => {
  assert.deepEqual(toolEnvironment({ PATH: "/bin", HOME: "/h", GITHUB_TOKEN: "t", NPM_TOKEN: "n", AWS_SECRET_ACCESS_KEY: "s" }),
    { PATH: "/bin", HOME: "/h", GITHUB_AUTH_TOKEN: "t" });
});

test("a maximal result is clean and complete", () => {
  const evaluated = evaluate(result(), REPO);
  assert.deepEqual([evaluated.findings, evaluated.coverage], ["none", "complete"]);
  assert.deepEqual(evaluated.actionable, []);
});

test("dangerous workflow, mutable action refs and broad tokens are actionable findings", () => {
  const evaluated = evaluate(result({ "Dangerous-Workflow": 0, "Pinned-Dependencies": 8, "Token-Permissions": 0 }), REPO);
  assert.equal(evaluated.findings, "present");
  assert.deepEqual(evaluated.actionable.map((entry) => entry.check), ["Dangerous-Workflow", "Pinned-Dependencies", "Token-Permissions"]);
});

test("a source-available license or low community checks are reported but not actionable", () => {
  const evaluated = evaluate(result({ License: 9, Contributors: 0, "CII-Best-Practices": 0 }), REPO);
  assert.equal(evaluated.findings, "present");
  assert.deepEqual(evaluated.actionable, []);
  assert.ok(!ACTIONABLE.includes("License"));
});

test("an inconclusive check (ruleset not visible) is unknown, not 0 or a pass, and coverage is partial", () => {
  const evaluated = evaluate(result({ "Branch-Protection": -1 }), REPO);
  assert.equal(evaluated.coverage, "partial");
  assert.deepEqual(evaluated.inconclusive, ["Branch-Protection"]);
  assert.ok(!evaluated.actionable.some((entry) => entry.check === "Branch-Protection"));
  assert.match(summary(tool, { ...evaluated, execution: "completed" }), /\| Branch-Protection \| \? \|/);
});

test("a missing check leaves coverage partial", () => {
  const evaluated = evaluate(result({}, { drop: ["SAST"] }), REPO);
  assert.equal(evaluated.coverage, "partial");
  assert.deepEqual(evaluated.missing, ["SAST"]);
});

test("output that is not Scorecard JSON is a tool failure", async () => {
  for (const stdout of ["panic: oops", JSON.stringify({ checks: "x" }), JSON.stringify({ ...result(), checks: [{ name: "x", score: 11, reason: "" }] })]) {
    const record = await scan(policy, "scorecard", "example/fixture", { ...quiet, runToolImpl: fakeRun([{ stdout }]) });
    assert.equal(record.execution, "failed", stdout);
    assert.equal(record.findings, "unknown");
  }
});

test("a rate limit is retried, then a success is used", async () => {
  const lines = [];
  const record = await scan(policy, "scorecard", "example/fixture", { ...quiet, write: (line) => lines.push(line), runToolImpl: fakeRun([
    { stderr: "error: GET https://api.github.com/x: 403 API rate limit exceeded\n", record: { execution: "failed", findings: "unknown", exitCode: 1 } },
    { stdout: JSON.stringify(result()) },
  ]) });
  assert.equal(record.execution, "completed");
  assert.equal(record.attempts, 2);
  assert.ok(lines.every((line) => !line.startsWith("::")));
});

test("a lasting rate limit, a timeout or another error is a failure, never a score", async () => {
  const limited = await scan(policy, "scorecard", "example/fixture", { ...quiet, runToolImpl: fakeRun([
    { stderr: "secondary rate limit\n", record: { execution: "failed", findings: "unknown", exitCode: 1 } }]) });
  assert.deepEqual([limited.execution, limited.findings, limited.coverage, limited.attempts], ["failed", "unknown", "unknown", 3]);
  assert.equal(limited.score, undefined);
  const timeout = await scan(policy, "scorecard", "example/fixture", { ...quiet, runToolImpl: fakeRun([
    { record: { execution: "timeout", findings: "unknown", exitCode: null } }]) });
  assert.deepEqual([timeout.execution, timeout.attempts], ["timeout", 1]);
  const other = await scan(policy, "scorecard", "example/fixture", { ...quiet, runToolImpl: fakeRun([
    { stderr: "repo not found\n", record: { execution: "failed", findings: "unknown", exitCode: 1 } }]) });
  assert.equal(other.attempts, 1);
});

test("scan passes the repository, JSON format and a token-free environment except the workflow token", async () => {
  const record = await scan(policy, "scorecard", "example/fixture", { ...quiet, runToolImpl: fakeRun([{ stdout: JSON.stringify(result()) }]) });
  assert.deepEqual(record.args, ["--repo=github.com/example/fixture", "--format=json", "--show-details"]);
  assert.deepEqual(record.options.env, { PATH: "/bin", HOME: "/h", GITHUB_AUTH_TOKEN: "t" });
  assert.equal(record.evaluatedCommit, "a".repeat(40));
});

test("a disabled scorecard installs nothing", async () => {
  const disabled = { ...policy, tools: policy.tools.map((entry) => entry.id === "scorecard" ? { ...entry, mode: "disabled" } : entry) };
  const directory = mkdtempSync(join(tmpdir(), "akra-scorecard-"));
  try {
    assert.equal(await install(disabled, directory, { fetchImpl: () => { throw new Error("no download expected"); } }), null);
  } finally { rmSync(directory, { recursive: true, force: true }); }
});

test("the result must name the requested repository, a valid commit, finite scores and unique checks", () => {
  assert.throws(() => evaluate(result(), "example/other"), /another repository/);
  assert.throws(() => evaluate({ ...result(), repo: { name: "github.com/example/fixture", commit: "" } }, REPO), /invalid commit/);
  const unknown = evaluate({ ...result(), repo: { name: "github.com/example/fixture", commit: "unknown" } }, REPO);
  assert.equal(unknown.coverage, "partial");
  const duplicated = result();
  duplicated.checks.push({ ...duplicated.checks[0], score: 0 });
  assert.throws(() => evaluate(duplicated, REPO), /duplicate checks/);
  for (const score of [Number.NaN, Infinity, 11]) assert.throws(() => evaluate({ ...result(), score }, REPO), /unexpected shape/);
  const bad = result();
  bad.checks[0].score = 2.5;
  assert.throws(() => evaluate(bad, REPO), /unexpected shape/);
});

test("retries stay inside the scan deadline, which leaves time in the 10 minute job for the record and upload", async () => {
  assert.ok(10 * 60 - SCAN_DEADLINE_SECONDS >= 120);
  let clock = 0;
  const timeouts = [];
  const limited = async (entry, command, args, options) => {
    timeouts.push(entry.timeoutSeconds);
    clock += entry.timeoutSeconds * 1000;
    options.stderr.write("403 API rate limit exceeded\n");
    return { tool: entry.id, execution: "failed", findings: "unknown", exitCode: 1, seconds: entry.timeoutSeconds };
  };
  const lines = [];
  const record = await scan(policy, "scorecard", REPO, { ...quiet, write: (line) => lines.push(line), runToolImpl: limited,
    now: () => clock, deadlineSeconds: 200, retryDelayMs: 0 });
  // 150 s, then the 50 s left; no third attempt.
  assert.deepEqual(timeouts, [150, 50]);
  assert.deepEqual(record.attemptSeconds, [150, 50]);
  assert.equal(record.totalSeconds, 200);
  assert.ok(lines.some((line) => line.includes("no time is left")));
});

test("external strings cannot break the summary table or start a workflow command", () => {
  const evaluated = evaluate(result({}, {}), REPO);
  evaluated.checks["Binary-Artifacts"].reason = "ok\n::error::injected | x\r::add-mask::y";
  const text = summary(tool, { ...evaluated, execution: "completed" });
  const row = text.split("\n").find((line) => line.startsWith("| Binary-Artifacts"));
  assert.equal(row, "| Binary-Artifacts | 10 | ok ::error::injected \\| x ::add-mask::y |");
  assert.ok(text.split("\n").every((line) => !line.startsWith("::")));
});
