import assert from "node:assert/strict";
import { test } from "node:test";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { main, summarize } from "./ci-quality-dependency-review.mjs";

const policy = JSON.parse(readFileSync(new URL("./ci-quality-policy.json", import.meta.url), "utf8"));
const tool = policy.tools.find((entry) => entry.id === "dependency-review");
const workflow = readFileSync(new URL("../.github/workflows/quality-dependency-review.yml", import.meta.url), "utf8");

// Mocked action outputs (the Change shape of actions/dependency-review-action). No real vulnerable package is used.
const change = (name, extra = {}) => ({ change_type: "added", manifest: "Cargo.lock", ecosystem: "cargo", name, version: "1.0.0",
  package_url: `pkg:cargo/${name}@1.0.0`, license: "MIT", scope: "runtime", vulnerabilities: [], ...extra });
const vulnerable = change("fixture-vulnerable", { vulnerabilities: [{ severity: "high", advisory_ghsa_id: "GHSA-xxxx-xxxx-xxxx",
  advisory_summary: "fixture", advisory_url: "https://example.invalid" }] });
const outputs = (changes, extra = {}) => ({ outcome: "success", dependencyChanges: JSON.stringify(changes),
  vulnerableChanges: "[]", invalidLicenseChanges: "[]", ...extra });

test("the policy pins the action by commit, keeps it advisory, and the workflow uses the same pin", () => {
  assert.equal(tool.mode, "advisory");
  assert.match(tool.pin, /^[0-9a-f]{40}$/);
  assert.ok(workflow.includes(`actions/dependency-review-action@${tool.pin} # v${tool.version}`));
});

test("the workflow is read-only, warn-only, posts no PR comment and reads no config file", () => {
  assert.doesNotMatch(workflow, /:\s*write\b/);
  for (const line of ["warn-only: true", "comment-summary-in-pr: never", "retry-on-snapshot-warnings: true", "continue-on-error: true"]) {
    assert.ok(workflow.includes(line), line);
  }
  assert.doesNotMatch(workflow, /config-file:/);
  // Action outputs reach the script through env, never through ${{ }} inside run.
  for (const run of workflow.matchAll(/run: (.*)/g)) assert.doesNotMatch(run[1], /\$\{\{/);
});

test("a safe addition is clean with complete coverage", () => {
  const record = summarize(tool, outputs([change("fixture-safe")]));
  assert.deepEqual([record.execution, record.findings, record.coverage], ["completed", "none", "complete"]);
  assert.deepEqual(record.changes, { added: 1, removed: 0 });
});

test("an introduced high advisory is a finding with its GHSA and severity, even though the step succeeded", () => {
  const record = summarize(tool, outputs([vulnerable], { vulnerableChanges: JSON.stringify([vulnerable]) }));
  assert.deepEqual([record.execution, record.findings], ["completed", "present"]);
  assert.deepEqual(record.severities, { high: 1 });
  assert.deepEqual(record.results.advisories[0], { name: "fixture-vulnerable", version: "1.0.0", ecosystem: "cargo",
    manifest: "Cargo.lock", scope: "runtime", ghsa: "GHSA-xxxx-xxxx-xxxx", severity: "high" });
});

test("a removed dependency is counted and is not a finding", () => {
  const record = summarize(tool, outputs([change("old", { change_type: "removed" })]));
  assert.deepEqual([record.findings, record.changes.removed], ["none", 1]);
});

test("an unknown license is a finding", () => {
  const unknown = change("fixture-unlicensed", { license: null });
  const record = summarize(tool, outputs([unknown], { invalidLicenseChanges: JSON.stringify([unknown]) }));
  assert.equal(record.findings, "present");
  assert.deepEqual(record.results.licenses, [{ name: "fixture-unlicensed", version: "1.0.0", ecosystem: "cargo", license: null }]);
});

test("a snapshot warning or no reported changes is never complete coverage", () => {
  const warned = summarize(tool, outputs([change("a")], { commentContent: "## Snapshot Warnings\nNo snapshots were found for the head SHA" }));
  assert.deepEqual([warned.findings, warned.coverage], ["none", "unverified"]);
  const empty = summarize(tool, { outcome: "success" });
  assert.deepEqual([empty.execution, empty.findings, empty.coverage], ["completed", "none", "unverified"]);
});

test("a failed, cancelled or missing step (API error, rate limit, missing graph) is a tool failure", () => {
  for (const outcome of ["failure", "cancelled", "skipped", undefined]) {
    const record = summarize(tool, { ...outputs([change("a")]), outcome });
    assert.deepEqual([record.execution, record.findings, record.coverage], ["failed", "unknown", "unknown"], String(outcome));
  }
});

test("outputs that are not JSON arrays are a tool failure", () => {
  for (const extra of [{ dependencyChanges: "{}" }, { vulnerableChanges: "not json" }]) {
    assert.equal(summarize(tool, outputs([], extra)).execution, "failed");
  }
});

test("record writes a run record and fails the step only on a tool failure", () => {
  const results = mkdtempSync(join(tmpdir(), "akra-dependency-review-"));
  const log = console.log;
  console.log = () => {};
  try {
    const environment = { AKRA_CI_QUALITY_RESULTS: results, REVIEW_BASE_SHA: "b".repeat(40), REVIEW_HEAD_SHA: "h".repeat(40) };
    main(["record"], { ...environment, REVIEW_OUTCOME: "success", REVIEW_DEPENDENCY_CHANGES: JSON.stringify([vulnerable]),
      REVIEW_VULNERABLE_CHANGES: JSON.stringify([vulnerable]) });
    assert.equal(process.exitCode, 0);
    main(["record"], { ...environment, REVIEW_OUTCOME: "failure" });
    assert.equal(process.exitCode, 1);
    const records = readFileSync(join(results, "runs.jsonl"), "utf8").trim().split("\n").map((line) => JSON.parse(line));
    assert.deepEqual(records.map((record) => [record.execution, record.findings]), [["completed", "present"], ["failed", "unknown"]]);
    assert.equal(records[0].commit, "h".repeat(40));
    assert.match(records[0].policyDigest, /^sha256:/);
  } finally {
    console.log = log;
    process.exitCode = 0;
    rmSync(results, { recursive: true, force: true });
  }
});
