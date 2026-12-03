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
// v5.0.0 prints invalid-license-changes as an object with three lists, not as an array.
const licenses = (kinds = {}) => JSON.stringify({ unlicensed: [], unresolved: [], forbidden: [], ...kinds });
const outputs = (changes, extra = {}) => ({ outcome: "success", dependencyChanges: JSON.stringify(changes),
  vulnerableChanges: "[]", invalidLicenseChanges: licenses(), commentContent: "# Dependency Review\n", ...extra });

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

test("license findings keep their three kinds; only forbidden licenses are blocking", () => {
  const unknown = change("fixture-unlicensed", { license: null });
  const record = summarize(tool, outputs([unknown], { invalidLicenseChanges: licenses({ unlicensed: [unknown] }) }));
  assert.deepEqual([record.execution, record.findings, record.coverage, record.blocking], ["completed", "present", "complete", 0]);
  assert.deepEqual(record.licenses, { forbidden: 0, unresolved: 0, unlicensed: 1 });
  assert.deepEqual(record.results.licenses.unlicensed, [{ name: "fixture-unlicensed", version: "1.0.0", ecosystem: "cargo", license: null }]);
  const forbidden = summarize(tool, outputs([unknown], { invalidLicenseChanges: licenses({ forbidden: [change("gpl", { license: "GPL-3.0" })] }) }));
  assert.equal(forbidden.blocking, 1);
});

test("unresolved licenses fail the v5.0.0 step even with warn-only: findings are kept, coverage is unverified", () => {
  const odd = change("fixture-odd-license", { license: "NOT-SPDX" });
  const record = summarize(tool, outputs([odd], { outcome: "failure", invalidLicenseChanges: licenses({ unresolved: [odd] }) }));
  assert.deepEqual([record.execution, record.findings, record.coverage], ["completed", "present", "unverified"]);
  assert.equal(record.licenses.unresolved, 1);
  assert.match(record.note, /another failure cannot be excluded/);
});

test("a failed step that unresolved licenses do not explain is a tool failure that still keeps received findings", () => {
  const record = summarize(tool, outputs([vulnerable], { outcome: "failure", vulnerableChanges: JSON.stringify([vulnerable]) }));
  assert.deepEqual([record.execution, record.findings, record.coverage], ["failed", "present", "unknown"]);
  assert.equal(record.results.advisories[0].ghsa, "GHSA-xxxx-xxxx-xxxx");
});

test("a missing vulnerability or license output while changes exist is a tool failure, not clean", () => {
  for (const name of ["vulnerableChanges", "invalidLicenseChanges"]) {
    const record = summarize(tool, outputs([change("a")], { [name]: undefined }));
    assert.deepEqual([record.execution, record.findings, record.coverage], ["failed", "unknown", "unknown"], name);
    assert.match(record.error, /missing action output/);
  }
});

test("a missing summary output (size limit) leaves coverage unverified", () => {
  const record = summarize(tool, outputs([change("a")], { commentContent: undefined }));
  assert.deepEqual([record.execution, record.findings, record.coverage], ["completed", "none", "unverified"]);
});

test("collection covers every severity; only the policy threshold counts as blocking", () => {
  assert.equal(tool.failOnSeverity, "high");
  assert.ok(workflow.includes(`fail-on-severity: ${tool.failOnSeverity}`));
  const withSeverity = (name, severity) => change(name, { vulnerabilities: [{ severity, advisory_ghsa_id: `GHSA-${severity}` }] });
  const all = ["low", "moderate", "high", "critical"].map((severity) => withSeverity(severity, severity));
  const record = summarize(tool, outputs(all, { vulnerableChanges: JSON.stringify(all) }));
  assert.deepEqual([record.vulnerabilities, record.collectFrom, record.enforceFrom, record.blocking], [4, "low", "high", 2]);
  const low = [withSeverity("low", "low")];
  assert.equal(summarize(tool, outputs(low, { vulnerableChanges: JSON.stringify(low) })).blocking, 0);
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
  for (const extra of [{ dependencyChanges: "{}" }, { vulnerableChanges: "not json" }, { invalidLicenseChanges: "[]" },
    { invalidLicenseChanges: JSON.stringify({ unlicensed: [] }) }]) {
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
      REVIEW_VULNERABLE_CHANGES: JSON.stringify([vulnerable]), REVIEW_INVALID_LICENSE_CHANGES: licenses() });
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
