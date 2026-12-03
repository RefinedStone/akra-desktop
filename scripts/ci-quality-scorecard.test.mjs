import assert from "node:assert/strict";
import { test } from "node:test";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ACTIONABLE, EXPECTED_CHECKS, evaluate, install, scan, summary, toolEnvironment } from "./ci-quality-scorecard.mjs";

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
  const evaluated = evaluate(result());
  assert.deepEqual([evaluated.findings, evaluated.coverage], ["none", "complete"]);
  assert.deepEqual(evaluated.actionable, []);
});

test("dangerous workflow, mutable action refs and broad tokens are actionable findings", () => {
  const evaluated = evaluate(result({ "Dangerous-Workflow": 0, "Pinned-Dependencies": 8, "Token-Permissions": 0 }));
  assert.equal(evaluated.findings, "present");
  assert.deepEqual(evaluated.actionable.map((entry) => entry.check), ["Dangerous-Workflow", "Pinned-Dependencies", "Token-Permissions"]);
});

test("a source-available license or low community checks are reported but not actionable", () => {
  const evaluated = evaluate(result({ License: 9, Contributors: 0, "CII-Best-Practices": 0 }));
  assert.equal(evaluated.findings, "present");
  assert.deepEqual(evaluated.actionable, []);
  assert.ok(!ACTIONABLE.includes("License"));
});

test("an inconclusive check (ruleset not visible) is unknown, not 0 or a pass, and coverage is partial", () => {
  const evaluated = evaluate(result({ "Branch-Protection": -1 }));
  assert.equal(evaluated.coverage, "partial");
  assert.deepEqual(evaluated.inconclusive, ["Branch-Protection"]);
  assert.ok(!evaluated.actionable.some((entry) => entry.check === "Branch-Protection"));
  assert.match(summary(tool, { ...evaluated, execution: "completed" }), /\| Branch-Protection \| \? \|/);
});

test("a missing check leaves coverage partial", () => {
  const evaluated = evaluate(result({}, { drop: ["SAST"] }));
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
