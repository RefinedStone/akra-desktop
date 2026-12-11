import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { test } from "node:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { LANGUAGES, elapsedSeconds, main, markdown, provenance, publishState, readSarif, summarize } from "./ci-quality-codeql.mjs";

const policy = JSON.parse(readFileSync(new URL("./ci-quality-policy.json", import.meta.url), "utf8"));
const tool = policy.tools.find((entry) => entry.id === "codeql");
const workflow = readFileSync(new URL("../.github/workflows/quality-codeql.yml", import.meta.url), "utf8");
const receipt = "6c81cd8e-b078-4ac3-a3be-1dad7dbd0b53";
const sarif = (results = [], invocation = { executionSuccessful: true }) => ({ version: "2.1.0",
  runs: [{ tool: { driver: { name: "CodeQL", semanticVersion: "2.27.6" } }, invocations: [invocation], results }] });
const alert = (ruleId, level = "warning") => ({ ruleId, level, message: { text: "PRIVATE-ALERT-MESSAGE" } });
const files = (...logs) => ({ files: logs.map((log) => ({ log })), errors: [] });
const notification = { descriptor: { id: "rust/diagnostics/extraction-errors" }, level: "error",
  message: { text: "PRIVATE-DIAGNOSTIC-MESSAGE" }, locations: [{ physicalLocation: { artifactLocation: { uri: "src/failure.rs", uriBaseId: "%SRCROOT%" } } }] };
function environment(directory) {
  return { CODEQL_LANGUAGE: "rust", CODEQL_OUTCOME: "success", CODEQL_UPLOAD: "always", CODEQL_SARIF_ID: receipt,
    CODEQL_SARIF_DIR: join(directory, "sarif"), CODEQL_SOURCE_ROOT: directory,
    CODEQL_STARTED_AT: String(Math.floor(Date.now() / 1000) - 5), CODEQL_SHA: "a".repeat(40), CODEQL_EXPECTED_SHA: "a".repeat(40),
    CODEQL_HARNESS_SHA: "b".repeat(40), CODEQL_EXPECTED_HARNESS_SHA: "b".repeat(40), CODEQL_ACTION_SHA: tool.pin,
    GITHUB_RUN_ID: "47723777928", GITHUB_RUN_ATTEMPT: "1", GITHUB_REPOSITORY: "RefinedStone/akra-desktop",
    GITHUB_REPOSITORY_ID: "1201646585", GITHUB_EVENT_NAME: "pull_request", GITHUB_REF: "refs/pull/3095/merge",
    GITHUB_WORKFLOW_REF: "RefinedStone/akra-desktop/.github/workflows/quality-codeql.yml@refs/pull/3095/merge",
    GITHUB_WORKFLOW_SHA: "c".repeat(40), AKRA_CI_QUALITY_RESULTS: join(directory, "results"),
    GITHUB_STEP_SUMMARY: join(directory, "summary.md") };
}
function capture(callback) {
  const previousLog = console.log, previousError = console.error, previousExit = process.exitCode, output = [];
  console.log = (...args) => output.push(args.join(" "));
  console.error = (...args) => output.push(args.join(" "));
  try { const result = callback(); return { result, exitCode: process.exitCode, output: output.join("\n") }; }
  finally { console.log = previousLog; console.error = previousError; process.exitCode = previousExit; }
}
function withFixture(callback) {
  const directory = mkdtempSync(join(tmpdir(), "akra-codeql-test-"));
  const env = environment(directory);
  mkdirSync(env.CODEQL_SARIF_DIR);
  writeFileSync(join(env.CODEQL_SARIF_DIR, "rust.sarif"), JSON.stringify(sarif([alert("rust/sql-injection")], {
    executionSuccessful: true, toolExecutionNotifications: [notification],
  })));
  try { callback(directory, env); } finally { rmSync(directory, { recursive: true, force: true }); }
}

test("policy and workflow keep the same pinned advisory CodeQL action", () => {
  assert.equal(tool.mode, "advisory");
  assert.match(tool.pin, /^[0-9a-f]{40}$/);
  const uses = [...workflow.matchAll(/github\/codeql-action\/(\w+)@([0-9a-f]+) # v([\d.]+)/g)];
  assert.deepEqual(uses.map((match) => match[1]), ["init", "analyze"]);
  for (const [, , pin, version] of uses) assert.deepEqual([pin, version], [tool.pin, tool.version]);
  assert.ok(workflow.includes(`CODEQL_ACTION_SHA: ${tool.pin}`));
});

test("Rust CodeQL treats only in-place local planner edits as non-Rust changes", () => {
  const modifiedOnly = workflow.match(/^\s*modified_only=\(\n([\s\S]*?)^\s*\)$/m)?.[1] ?? "";
  assert.match(modifiedOnly, /^\s+scripts\/agent-plan\.mjs$/m);
  assert.match(modifiedOnly, /^\s+scripts\/agent-plan\.test\.mjs$/m);
  assert.doesNotMatch(modifiedOnly, /ci-plan-inputs|ci-impact-plan|check_native_pr/);
  assert.match(workflow, /--no-renames --diff-filter=ADT[^\n]*\n\s+"\$\{modified_only\[@\]\}"/);
});

test("workflow preserves the trusted base recorder, least privilege, no build and env-only interpolation", () => {
  assert.doesNotMatch(workflow, /pull_request_target|workflow_run/);
  assert.equal([...workflow.matchAll(/security-events: write/g)].length, 1);
  assert.doesNotMatch(workflow, /contents: write|autobuild|npm (ci|install)|cargo build/);
  for (const language of LANGUAGES) assert.ok(workflow.includes(`- language: ${language}\n            build-mode: none`), language);
  assert.ok(workflow.includes("continue-on-error: true"));
  assert.ok(workflow.includes("persist-credentials: false"));
  assert.ok(workflow.includes("ref: ${{ github.event.pull_request.base.sha || github.sha }}"));
  assert.ok(workflow.includes("node .quality-harness/scripts/ci-quality-codeql.mjs record"));
  for (const line of workflow.matchAll(/run: (.*)/g)) assert.doesNotMatch(line[1], /\$\{\{/);
  for (const expected of [
    "CODEQL_SHA: ${{ steps.source_checkout.outputs.commit }}", "CODEQL_EXPECTED_SHA: ${{ github.sha }}",
    "CODEQL_HARNESS_SHA: ${{ steps.harness_checkout.outputs.commit }}",
    "CODEQL_EXPECTED_HARNESS_SHA: ${{ github.event.pull_request.base.sha || github.sha }}",
    "CODEQL_SOURCE_ROOT: ${{ github.workspace }}",
  ]) assert.ok(workflow.includes(expected), expected);
});

test("successful zero-alert SARIF does not claim extraction completeness without Rust metrics", () => {
  const record = summarize(tool, { language: "rust", outcome: "success", sarif: files(sarif()), upload: "always", sarifId: receipt, seconds: 61.5 });
  assert.deepEqual([record.execution, record.findings, record.coverage, record.publish], ["completed", "none", "unknown", "succeeded"]);
  assert.deepEqual([record.sarifId, record.seconds, record.runCount], [receipt, 61.5, 1]);
  assert.equal(record.alertCount, 0);
  assert.equal(record.extraction.runs[0].metrics.successfullyExtractedFiles.value, null);
});

test("alerts are counted by safe rule and level without affecting advisory execution", () => {
  const record = summarize(tool, { language: "actions", outcome: "success", upload: "never",
    sarif: files(sarif([alert("actions/code-injection/critical", "error"), alert("actions/untrusted-checkout"), alert("actions/untrusted-checkout")])) });
  assert.equal(record.findings, "present");
  assert.equal(record.alertCount, 3);
  assert.deepEqual(record.rules, { "actions/code-injection/critical": 1, "actions/untrusted-checkout": 2 });
  assert.deepEqual(record.levels, { error: 1, warning: 2 });
  assert.equal(record.publish, "not-attempted");
  assert.equal(record.execution, "completed");
  assert.doesNotMatch(JSON.stringify(record), /PRIVATE-/);
});

test("extraction errors and unsuccessful invocations are partial; failed outcome still keeps diagnostics", () => {
  const log = sarif([], { executionSuccessful: false, toolExecutionNotifications: [notification] });
  const success = summarize(tool, { language: "rust", outcome: "success", sarif: files(log), sourceRoot: "/repo" });
  assert.deepEqual([success.execution, success.coverage, success.extractionErrors, success.unsuccessfulRuns], ["completed", "partial", 1, 1]);
  for (const outcome of ["failure", "cancelled", "skipped", "PRIVATE-OUTCOME"]) {
    const failed = summarize(tool, { language: "rust", outcome, sarif: files(log), sourceRoot: "/repo" });
    assert.deepEqual([failed.execution, failed.findings, failed.coverage], ["failed", "unknown", "unknown"]);
    assert.equal(failed.diagnostics.count, 1);
    assert.equal(failed.diagnostics.locations[0].path, "src/failure.rs");
    assert.equal(failed.extractionErrors, 1);
    assert.doesNotMatch(markdown(failed), /\(0: none\)|PRIVATE-/);
  }
});

test("malformed/missing SARIF and unknown language fail with fixed raw-free error codes", () => {
  const missingInvocation = sarif(); missingInvocation.runs[0].invocations = [];
  const cases = [null, files({ version: "2.1.0", runs: [] }), files({ version: "2.1.0" }), files(missingInvocation), files([])];
  for (const sarifInput of cases) {
    const record = summarize(tool, { language: "rust", outcome: "success", sarif: sarifInput });
    assert.deepEqual([record.execution, record.findings, record.coverage], ["failed", "unknown", "unknown"]);
    assert.match(record.error, /^SARIF_[A-Z_]+$/);
  }
  const unknown = summarize(tool, { language: "PRIVATE-LANGUAGE", outcome: "success", sarif: files(sarif()) });
  assert.equal(unknown.language, "unknown");
  assert.equal(unknown.error, "CODEQL_LANGUAGE_INVALID");
  assert.doesNotMatch(JSON.stringify(unknown), /PRIVATE-/);
});

test("publish uses a bounded UUID receipt, distinguishes not attempted and rejects arbitrary text", () => {
  assert.deepEqual(publishState({ upload: "never", outcome: "success", sarifId: receipt }), { uploadRequested: false, sarifId: null, publish: "not-attempted" });
  assert.equal(publishState({ upload: "always", outcome: "success", sarifId: receipt }).publish, "succeeded");
  assert.equal(publishState({ upload: "always", outcome: "failure", sarifId: receipt }).publish, "failed");
  for (const sarifId of ["", "PRIVATE-TOKEN", "x\n::error::PRIVATE-TOKEN"]) {
    const result = publishState({ upload: "always", outcome: "success", sarifId });
    assert.deepEqual([result.publish, result.sarifId], ["failed", null]);
  }
  assert.ok(workflow.includes("CODEQL_SARIF_ID: ${{ steps.analyze.outputs.sarif-id }}"));
});

test("elapsed seconds are finite, nonnegative and limited to one job day", () => {
  assert.equal(elapsedSeconds("100", 161.54), 61.5);
  assert.equal(elapsedSeconds(undefined, 161), null);
  assert.equal(elapsedSeconds("200", 100), null);
  assert.equal(elapsedSeconds("100", 1_000_000), null);
  assert.ok(workflow.includes('echo "CODEQL_STARTED_AT=$(date +%s)" >> "$GITHUB_ENV"'));
});

test("source, harness, action and producer bindings reject missing, mismatched and hostile values independently", () => {
  const env = environment("/repo");
  assert.deepEqual(provenance(tool, env).errors, []);
  for (const [key, value, error] of [
    ["CODEQL_SHA", "d".repeat(40), "CODEQL_SOURCE_BINDING_INVALID"],
    ["CODEQL_EXPECTED_SHA", undefined, "CODEQL_SOURCE_BINDING_INVALID"],
    ["CODEQL_HARNESS_SHA", "d".repeat(40), "CODEQL_HARNESS_BINDING_INVALID"],
    ["CODEQL_ACTION_SHA", "d".repeat(40), "CODEQL_ACTION_BINDING_INVALID"],
    ["CODEQL_SOURCE_ROOT", "relative/PRIVATE-ROOT", "CODEQL_SOURCE_ROOT_INVALID"],
    ["GITHUB_RUN_ID", "PRIVATE-RUN", "CODEQL_PRODUCER_BINDING_INVALID"],
    ["GITHUB_WORKFLOW_REF", "PRIVATE-WORKFLOW", "CODEQL_PRODUCER_BINDING_INVALID"],
    ["GITHUB_EVENT_NAME", "PRIVATE-EVENT", "CODEQL_PRODUCER_BINDING_INVALID"],
    ["GITHUB_REF", "PRIVATE-REF", "CODEQL_PRODUCER_BINDING_INVALID"],
  ]) {
    const proof = provenance(tool, { ...env, [key]: value });
    assert.ok(proof.errors.includes(error), key);
    assert.doesNotMatch(JSON.stringify(proof), /PRIVATE-/);
  }
});

test("record writes bounded source/producer/raw-file evidence and remains advisory on real findings", () => withFixture((directory, env) => {
  const captured = capture(() => main(["record"], env));
  assert.equal(captured.exitCode, 0);
  const record = JSON.parse(readFileSync(join(env.AKRA_CI_QUALITY_RESULTS, "runs.jsonl"), "utf8"));
  assert.equal(record.execution, "completed");
  assert.equal(record.findings, "present");
  assert.equal(record.commit, "a".repeat(40));
  assert.equal(record.provenance.harness.actualSha, "b".repeat(40));
  assert.equal(record.provenance.action.actualSha, tool.pin);
  assert.equal(record.provenance.producer.runId, "47723777928");
  assert.equal(record.files[0].sha256, createHash("sha256").update(readFileSync(join(env.CODEQL_SARIF_DIR, "rust.sarif"))).digest("hex"));
  assert.equal(record.codeqlVersion, "2.27.6");
  assert.equal(record.version, tool.version);
  assert.ok(record.seconds >= 4 && record.seconds < 60);
  assert.doesNotMatch(JSON.stringify(record) + captured.output + readFileSync(env.GITHUB_STEP_SUMMARY, "utf8"), /PRIVATE-|rust\.sarif/);
  assert.ok(!JSON.stringify(record).includes(directory));
}));

test("analyze failure and bad sibling JSON remain failed while retaining usable diagnostic evidence", () => withFixture((directory, env) => {
  const failed = capture(() => main(["record"], { ...env, CODEQL_OUTCOME: "failure" }));
  assert.equal(failed.exitCode, 1);
  assert.equal(failed.result.findings, "unknown");
  assert.equal(failed.result.diagnostics.count, 1);
  writeFileSync(join(env.CODEQL_SARIF_DIR, "PRIVATE-FILE.sarif"), "{PRIVATE-JSON-TOKEN");
  const broken = capture(() => main(["record"], env));
  assert.equal(broken.exitCode, 1);
  assert.equal(broken.result.diagnostics.count, null);
  assert.equal(broken.result.diagnostics.observedCount, 1);
  assert.ok(broken.result.errors.includes("SARIF_JSON_INVALID"));
  assert.match(broken.output, /execution error notifications: unknown \(observed 1\)/);
  assert.match(broken.output, /unsuccessful runs: unknown \(observed 0\)/);
  assert.doesNotMatch(broken.output + JSON.stringify(broken.result), /PRIVATE-/);
  assert.deepEqual(readSarif(join(directory, "missing")).errors, ["SARIF_MISSING"]);
}));

test("main does not call unbound source evidence successful or reflect invalid runtime metadata", () => withFixture((directory, env) => {
  const captured = capture(() => main(["record"], { ...env, CODEQL_SHA: "PRIVATE-SHA", GITHUB_REF: "PRIVATE-REF",
    GITHUB_RUN_ID: "PRIVATE-RUN", GITHUB_WORKFLOW_SHA: "PRIVATE-WORKFLOW-SHA", GITHUB_REPOSITORY: "PRIVATE-REPO" }));
  assert.equal(captured.exitCode, 1);
  assert.equal(captured.result.execution, "failed");
  assert.equal(captured.result.diagnostics.count, 1);
  assert.equal(captured.result.commit, null);
  assert.equal(captured.result.ref, null);
  assert.doesNotMatch(captured.output + JSON.stringify(captured.result), /PRIVATE-/);
  const onlyRef = capture(() => main(["record"], { ...env, GITHUB_REF: "PRIVATE-REF" }));
  assert.equal(onlyRef.exitCode, 1);
  assert.deepEqual(onlyRef.result.provenance.errors, ["CODEQL_PRODUCER_BINDING_INVALID"]);
}));

test("record/summary/policy filesystem failures have fixed codes and never emit OS stacks or paths", () => withFixture((directory, env) => {
  const occupied = join(directory, "PRIVATE-OCCUPIED"); writeFileSync(occupied, "occupied");
  const recordFailure = capture(() => main(["record"], { ...env, AKRA_CI_QUALITY_RESULTS: occupied }));
  assert.equal(recordFailure.exitCode, 1);
  assert.ok(recordFailure.output.includes("CODEQL_RECORD_WRITE_FAILED"));
  const summaryFailure = capture(() => main(["record"], { ...env, GITHUB_STEP_SUMMARY: directory }));
  assert.equal(summaryFailure.exitCode, 1);
  assert.ok(summaryFailure.output.includes("CODEQL_SUMMARY_WRITE_FAILED"));
  const last = readFileSync(join(env.AKRA_CI_QUALITY_RESULTS, "runs.jsonl"), "utf8").trim().split("\n").at(-1);
  assert.ok(JSON.parse(last).errors.includes("CODEQL_SUMMARY_WRITE_FAILED"));
  const invalidPolicy = join(directory, "PRIVATE-POLICY"); writeFileSync(invalidPolicy, "PRIVATE-JSON");
  const policyFailure = capture(() => main(["record"], { ...env, AKRA_CI_QUALITY_POLICY: invalidPolicy }));
  assert.equal(policyFailure.exitCode, 1);
  assert.equal(policyFailure.output, "CODEQL_RECORDER_FAILED");
  assert.doesNotMatch(recordFailure.output + summaryFailure.output + policyFailure.output, /PRIVATE-|EEXIST|EISDIR|at main|node:fs/);
}));
