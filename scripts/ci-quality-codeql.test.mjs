import assert from "node:assert/strict";
import { test } from "node:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { LANGUAGES, main, readSarif, summarize } from "./ci-quality-codeql.mjs";

const policy = JSON.parse(readFileSync(new URL("./ci-quality-policy.json", import.meta.url), "utf8"));
const tool = policy.tools.find((entry) => entry.id === "codeql");
const workflow = readFileSync(new URL("../.github/workflows/quality-codeql.yml", import.meta.url), "utf8");

// A minimal SARIF log in the shape CodeQL writes. No real alert or source is used.
const sarif = (results = [], invocation = { executionSuccessful: true, toolExecutionNotifications: [] }) => ({
  version: "2.1.0", runs: [{ tool: { driver: { name: "CodeQL", semanticVersion: "2.0.0" } }, invocations: [invocation], results }],
});
const alert = (ruleId, level = "warning") => ({ ruleId, level, message: { text: "fixture" } });

test("the policy pins codeql-action by commit, keeps it advisory, and every action step uses the same pin", () => {
  assert.equal(tool.mode, "advisory");
  assert.match(tool.pin, /^[0-9a-f]{40}$/);
  const uses = [...workflow.matchAll(/github\/codeql-action\/(\w+)@([0-9a-f]+) # v([\d.]+)/g)];
  assert.deepEqual(uses.map((match) => match[1]), ["init", "analyze"]);
  for (const [, , pin, version] of uses) assert.deepEqual([pin, version], [tool.pin, tool.version]);
});

test("the workflow uses least privilege, no build, no privileged trigger and keeps alerts advisory", () => {
  assert.doesNotMatch(workflow, /pull_request_target|workflow_run/);
  assert.equal([...workflow.matchAll(/security-events: write/g)].length, 1);
  assert.doesNotMatch(workflow, /contents: write|autobuild|npm (ci|install)|cargo build/);
  for (const language of LANGUAGES) assert.ok(workflow.includes(`- language: ${language}\n            build-mode: none`), language);
  assert.ok(workflow.includes("continue-on-error: true"));
  assert.ok(workflow.includes("persist-credentials: false"));
  // Step values reach scripts through env, never through ${{ }} inside run.
  for (const run of workflow.matchAll(/run: (.*)/g)) assert.doesNotMatch(run[1], /\$\{\{/);
});

test("a successful analysis without alerts is clean with complete coverage", () => {
  const record = summarize(tool, { language: "rust", outcome: "success", sarif: [sarif()], upload: "always" });
  assert.deepEqual([record.execution, record.findings, record.coverage, record.publish], ["completed", "none", "complete", "uploaded"]);
  assert.equal(record.alertCount, 0);
});

test("alerts are counted by rule and level", () => {
  const record = summarize(tool, { language: "actions", outcome: "success", upload: "never",
    sarif: [sarif([alert("actions/code-injection/critical", "error"), alert("actions/untrusted-checkout"), alert("actions/untrusted-checkout")])] });
  assert.equal(record.findings, "present");
  assert.equal(record.alertCount, 3);
  assert.deepEqual(record.rules, { "actions/code-injection/critical": 1, "actions/untrusted-checkout": 2 });
  assert.deepEqual(record.levels, { error: 1, warning: 2 });
  assert.equal(record.publish, "not-attempted");
});

test("extraction errors or an unsuccessful invocation make coverage partial, not complete", () => {
  const noisy = summarize(tool, { language: "rust", outcome: "success", upload: "always",
    sarif: [sarif([], { executionSuccessful: true, toolExecutionNotifications: [{ level: "error", message: { text: "macro" } }] })] });
  assert.deepEqual([noisy.execution, noisy.coverage, noisy.extractionErrors], ["completed", "partial", 1]);
  const unsuccessful = summarize(tool, { language: "rust", outcome: "success", upload: "always", sarif: [sarif([], { executionSuccessful: false })] });
  assert.equal(unsuccessful.coverage, "partial");
});

test("a failed step, missing SARIF, an empty log or an unknown language are failures, not clean results", () => {
  const cases = [
    { language: "rust", outcome: "failure", sarif: [sarif()] },
    { language: "rust", outcome: "", sarif: [sarif()] },
    { language: "rust", outcome: "success", sarif: null },
    { language: "rust", outcome: "success", sarif: [{ version: "2.1.0", runs: [] }] },
    { language: "rust", outcome: "success", sarif: [{ version: "2.1.0", runs: [{ tool: {} }] }] },
    { language: "python", outcome: "success", sarif: [sarif()] },
  ];
  for (const input of cases) {
    const record = summarize(tool, { ...input, upload: "always" });
    assert.deepEqual([record.execution, record.findings, record.coverage], ["failed", "unknown", "unknown"], JSON.stringify(input));
  }
});

test("record reads the SARIF directory, writes runs.jsonl and fails the step only on a failed analysis", () => {
  const directory = mkdtempSync(join(tmpdir(), "akra-codeql-test-"));
  const previous = process.exitCode;
  try {
    const sarifDir = join(directory, "sarif");
    mkdirSync(sarifDir);
    writeFileSync(join(sarifDir, "rust.sarif"), JSON.stringify(sarif([alert("rust/sql-injection")])));
    assert.equal(readSarif(join(directory, "missing")), null);
    const environment = { CODEQL_LANGUAGE: "rust", CODEQL_OUTCOME: "success", CODEQL_SARIF_DIR: sarifDir, CODEQL_UPLOAD: "always",
      CODEQL_SHA: "a".repeat(40), AKRA_CI_QUALITY_RESULTS: join(directory, "results") };
    main(["record"], environment);
    assert.equal(process.exitCode, 0);
    writeFileSync(join(sarifDir, "broken.sarif"), "{");
    main(["record"], environment);
    assert.equal(process.exitCode, 1);
    const records = readFileSync(join(directory, "results", "runs.jsonl"), "utf8").trim().split("\n").map((line) => JSON.parse(line));
    assert.deepEqual(records.map((record) => [record.execution, record.findings]), [["completed", "present"], ["failed", "unknown"]]);
    assert.equal(records[0].commit, "a".repeat(40));
  } finally {
    process.exitCode = previous;
    rmSync(directory, { recursive: true, force: true });
  }
});
