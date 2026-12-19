import assert from "node:assert/strict";
import { test } from "node:test";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { main, summarize } from "./ci-quality-dependency-review.mjs";

const policy = JSON.parse(readFileSync(new URL("./ci-quality-policy.json", import.meta.url), "utf8"));
const tool = policy.tools.find((entry) => entry.id === "dependency-review");
const workflow = readFileSync(new URL("../.github/workflows/quality-dependency-review.yml", import.meta.url), "utf8");
const desktopPackage = JSON.parse(readFileSync(new URL("../desktop/package.json", import.meta.url), "utf8"));
const desktopLock = JSON.parse(readFileSync(new URL("../desktop/package-lock.json", import.meta.url), "utf8"));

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

test("only the own git dependency skips the license check, and no advisory is allowed", () => {
  const dependency = desktopPackage.dependencies["akra-tunnel-core"];
  const packageUrl = "pkg:npm/akra-tunnel-core";
  const lockEntry = desktopLock.packages["node_modules/akra-tunnel-core"];
  const expectedPrefix = "git+https://github.com/RefinedStone/akra-tunnel-core.git#";
  assert.ok(dependency.startsWith(expectedPrefix));
  assert.match(dependency.slice(expectedPrefix.length), /^[0-9a-f]{40}$/);
  assert.equal(lockEntry.resolved, dependency, "the lockfile must pin the exact manifest commit");
  assert.equal(lockEntry.license, "MIT", "the narrow exception must match the declared package license");
  assert.deepEqual([...workflow.matchAll(/allow-dependencies-licenses: (.*)/g)].map((match) => match[1]), [packageUrl]);
  assert.doesNotMatch(workflow, /allow-ghsas:/);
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
    manifest: "Cargo.lock", scope: "runtime", change_type: "added", package_url: "pkg:cargo/fixture-vulnerable@1.0.0",
    source_repository_url: null, gitDeclaration: null, identityIssues: [], ghsa: "GHSA-xxxx-xxxx-xxxx", severity: "high" });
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
  assert.deepEqual(record.results.licenses.unlicensed, [{ name: "fixture-unlicensed", version: "1.0.0", ecosystem: "cargo", license: null,
    change_type: "added", manifest: "Cargo.lock", scope: "runtime", package_url: "pkg:cargo/fixture-unlicensed@1.0.0",
    source_repository_url: null, gitDeclaration: null, identityIssues: [] }]);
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


test("lock semver and versionless PURLs preserve API nulls without guessing a Git commit", () => {
  const rows = ["0.2.1", "0.2.2"].map((version, index) => change("akra-tunnel-core", {
    manifest: "desktop/package-lock.json", ecosystem: "npm", version,
    package_url: "pkg:npm/akra-tunnel-core", source_repository_url: null, license: null,
    change_type: index ? "added" : "removed",
  }));
  const record = summarize(tool, outputs(rows, { invalidLicenseChanges: licenses({ unlicensed: rows }) }));
  assert.deepEqual(record.changes, { added: 1, removed: 1 });
  assert.equal(record.results.changes.length, 2);
  for (let index = 0; index < rows.length; index += 1) {
    const actual = record.results.changes[index];
    assert.equal(actual.version, rows[index].version);
    assert.equal(actual.package_url, rows[index].package_url);
    assert.equal(actual.source_repository_url, null);
    assert.equal(actual.gitDeclaration, null);
    assert.deepEqual(actual.identityIssues, []);
  }
  assert.deepEqual(record.results.licenses.unlicensed.map((row) => row.license), [null, null]);
  assert.equal(record.licenses.unlicensed, 2);
  assert.equal(record.blocking, 0);
  assert.equal(record.identityPartial, false);
  assert.equal(record.coverage, "complete");
});

test("the two observed Git pins remain distinct declarations from version, not API source URLs", () => {
  const repository = "https://github.com/RefinedStone/akra-tunnel-core.git";
  const commits = ["e10ad9908a83e7d0bbb671d34522eb5d0c14ddec", "54a14d9278a8f00091d9c199e585543a4555947d"];
  const rows = commits.map((commit, index) => change("akra-tunnel-core", {
    manifest: "desktop/package.json", ecosystem: "npm", version: "git+" + repository + "#" + commit,
    package_url: "pkg:npm/akra-tunnel-core", source_repository_url: null, license: null,
    change_type: index ? "added" : "removed",
  }));
  const record = summarize(tool, outputs(rows));
  assert.deepEqual(record.results.changes.map((row) => row.gitDeclaration),
    commits.map((commit) => ({ source: "version", repository, commit })));
  assert.deepEqual(record.results.changes.map((row) => row.version), rows.map((row) => row.version));
  assert.deepEqual(record.results.changes.map((row) => row.source_repository_url), [null, null]);
  assert.deepEqual(record.results.changes.map((row) => row.package_url), ["pkg:npm/akra-tunnel-core", "pkg:npm/akra-tunnel-core"]);
  assert.equal(record.identityPartial, false);
});

test("manifest, scope and direction keep same-name same-version rows in their original order", () => {
  const rows = [
    change("same", { manifest: "desktop/package.json", scope: "runtime", change_type: "removed" }),
    change("same", { manifest: "desktop/package-lock.json", scope: "development" }),
    change("same", { manifest: "desktop/package.json", scope: null }),
    change("same", { manifest: "desktop/package.json", scope: "runtime", change_type: "removed" }),
  ];
  const record = summarize(tool, outputs(rows));
  assert.deepEqual(record.results.changes.map(({ manifest, scope, change_type }) => ({ manifest, scope, change_type })),
    rows.map(({ manifest, scope, change_type }) => ({ manifest, scope, change_type })));
  assert.deepEqual(record.changes, { added: 2, removed: 2 });
  assert.equal(record.results.changes.length, 4);
});

test("safe symbolic, short and encoded refs are unknown Git pins without reducing coverage", () => {
  const prefix = "git+https://example.invalid/owner/repo.git";
  const versions = ["1.2.3", "^1.0.0", "2026.한국어", prefix, prefix + "#main", prefix + "#feature/next",
    prefix + "#v1.2.3", prefix + "#abcdef", prefix + "#" + "%61".repeat(40), "https://example.invalid/package.tgz"];
  const rows = versions.map((version) => change("safe", { version, package_url: "pkg:npm/safe", source_repository_url: null }));
  const record = summarize(tool, outputs(rows));
  assert.deepEqual(record.results.changes.map((row) => row.version), versions);
  assert.ok(record.results.changes.every((row) => row.gitDeclaration === null && row.identityIssues.length === 0));
  assert.equal(record.coverage, "complete");
  assert.equal(record.identityPartial, false);
  const uppercase = prefix + "#" + "ABCDEF0123".repeat(4);
  const declared = summarize(tool, outputs([change("safe", { version: uppercase })])).results.changes[0];
  assert.equal(declared.version, uppercase);
  assert.equal(declared.gitDeclaration.commit, "abcdef0123".repeat(4));
});

test("safe repository URLs, scoped PURLs, qualifiers and subpaths retain their exact spelling", () => {
  const purls = [
    "pkg:npm/name",
    "pkg:npm/%40scope/name@1.2.3",
    "pkg:cargo/name@1.0.0?arch=x86_64&distro=ubuntu#src/lib",
    "pkg:npm/%40scope/name@1.2.3?repository_url=https%3A%2F%2Fexample.invalid%2Fowner%2Frepo#src/lib",
    "pkg:generic/name@1+build?os=linux&checksum=sha256%3Aabc#한국어/파일",
  ];
  const rows = purls.map((package_url) => change("안전한 이름", {
    manifest: "공백 경로/package.json", package_url, source_repository_url: "https://example.invalid/owner/repo.git",
  }));
  const record = summarize(tool, outputs(rows));
  assert.deepEqual(record.results.changes.map((row) => row.package_url), purls);
  assert.ok(record.results.changes.every((row) => row.name === "안전한 이름"
    && row.manifest === "공백 경로/package.json" && row.source_repository_url === "https://example.invalid/owner/repo.git"));
  assert.equal(record.identityPartial, false);
  assert.equal(record.coverage, "complete");
});

test("identity fields use UTF-8 byte bounds without truncation or Unicode normalization", () => {
  const boundary = "한".repeat(1365) + "a";
  assert.equal(Buffer.byteLength(boundary), 4096);
  const record = summarize(tool, outputs([change(boundary, { package_url: "pkg:cargo/fixture" }),
    change(boundary + "b", { package_url: "pkg:cargo/fixture" })]));
  assert.equal(record.results.changes[0].name, boundary);
  assert.deepEqual(record.results.changes[0].identityIssues, []);
  assert.equal(record.results.changes[1].name, null);
  assert.deepEqual(record.results.changes[1].identityIssues, [{ field: "name", reason: "too-long" }]);
  assert.equal(record.results.changes.length, 2);
  assert.deepEqual(record.changes, { added: 2, removed: 0 });
  assert.equal(record.coverage, "unverified");
});

test("invalid field types, Unicode and controls omit only that field and mark partial identity", () => {
  const cases = [
    ["version", 12, "type"], ["source_repository_url", {}, "type"], ["package_url", [], "type"],
    ["name", "bad" + String.fromCharCode(0xd800), "unicode"], ["manifest", "bad\npath", "control"],
    ["scope", "run\u0085time", "control"], ["ecosystem", "bad\u2028value", "control"],
  ];
  for (const [field, value, reason] of cases) {
    const record = summarize(tool, outputs([change("fixture", { [field]: value })]));
    assert.equal(record.results.changes.length, 1, field);
    assert.equal(record.results.changes[0][field], null, field);
    assert.deepEqual(record.results.changes[0].identityIssues, [{ field, reason }], field);
    assert.deepEqual([record.execution, record.findings, record.coverage, record.identityPartial],
      ["completed", "none", "unverified", true], field);
    assert.deepEqual(record.changes, { added: 1, removed: 0 }, field);
  }
});

test("credential and query URLs cannot leak through version, API source, PURL or errors", () => {
  const marker = "identity-fixture-marker";
  const cases = [
    ["version", "git+https://user:" + marker + "@example.invalid/repo.git#" + "a".repeat(40)],
    ["version", "git+https://user:" + marker + "@example.invalid/repo.git#main"],
    ["version", "git+https://example.invalid/repo.git?token=" + marker + "#" + "a".repeat(40)],
    ["version", "git+ssh://user:" + marker + "@example.invalid/repo.git"],
    ["version", encodeURIComponent("https://user:" + marker + "@example.invalid/repo.git")],
    ["source_repository_url", "https://user:" + marker + "@example.invalid/repo.git"],
    ["source_repository_url", "https://example.invalid/repo.git?token=" + marker],
    ["source_repository_url", "https://example.invalid/repo.git#" + marker],
    ["package_url", "pkg:npm/name?repository_url=" + encodeURIComponent("https://user:" + marker + "@example.invalid/repo")],
    ["package_url", "pkg:npm/name?download_url=" + encodeURIComponent("https://example.invalid/file?token=" + marker)],
    ["package_url", "pkg:npm/name?access_token=" + marker],
    ["package_url", "pkg:npm/name@" + encodeURIComponent("git+https://user:" + marker + "@example.invalid/repo#main")],
  ];
  for (const [field, value] of cases) {
    const record = summarize(tool, outputs([change("fixture", { [field]: value })]));
    assert.equal(record.results.changes[0][field], null, field);
    assert.equal(record.results.changes[0].identityIssues.length, 1, field);
    assert.equal(record.identityPartial, true, field);
    assert.ok(!JSON.stringify(record).includes(marker), field);
  }
});

test("invalid URL spelling and malformed PURLs are not silently normalized into new identities", () => {
  const cases = [
    ["source_repository_url", " https://example.invalid/repo"],
    ["source_repository_url", "https://example.invalid\\repo"],
    ["source_repository_url", "https://example.invalid/repo%0a"],
    ["source_repository_url", "https://example.invalid/repo%ZZ"],
    ["version", "git+https://example.invalid/repo.git#" + "a".repeat(40) + "\n"],
    ["version", "git+https://example.invalid/repo.git#" + "a".repeat(40) + "#extra"],
    ["package_url", "pkg:npm/name?arch=x64&arch=arm64"],
    ["package_url", "pkg:npm/name?arch=%0a"],
    ["package_url", "pkg:npm/name?arch=%ZZ"],
    ["package_url", "pkg:npm/name#../private"],
  ];
  for (const [field, value] of cases) {
    const record = summarize(tool, outputs([change("fixture", { [field]: value })]));
    assert.equal(record.results.changes[0][field], null, field);
    assert.equal(record.results.changes[0].gitDeclaration, null, field);
    assert.equal(record.coverage, "unverified", field);
  }
});

test("partial identities preserve every finding, license bucket and blocking count", () => {
  const unsafe = { version: "git+https://example.invalid/repo?token=identity-fixture-marker", license: null };
  const high = change("high", { ...unsafe, vulnerabilities: [{ severity: "high", advisory_ghsa_id: "GHSA-fixture-high" }] });
  const low = change("low", { ...unsafe, vulnerabilities: [{ severity: "low", advisory_ghsa_id: "GHSA-fixture-low" }] });
  const removed = change("old", { ...unsafe, change_type: "removed" });
  const record = summarize(tool, outputs([high, low, removed], {
    vulnerableChanges: JSON.stringify([high, low]), deniedChanges: JSON.stringify([high]),
    invalidLicenseChanges: licenses({ forbidden: [high], unresolved: [low], unlicensed: [removed] }),
  }));
  assert.deepEqual([record.execution, record.findings, record.coverage, record.blocking],
    ["completed", "present", "unverified", 3]);
  assert.equal(record.vulnerabilities, 2);
  assert.deepEqual(record.severities, { high: 1, low: 1 });
  assert.deepEqual(record.licenses, { forbidden: 1, unresolved: 1, unlicensed: 1 });
  assert.equal(record.denied, 1);
  assert.deepEqual(record.changes, { added: 2, removed: 1 });
  assert.equal(record.results.advisories.length, 2);
  assert.equal(record.results.denied.length, 1);
  for (const kind of ["forbidden", "unresolved", "unlicensed"]) {
    assert.equal(record.results.licenses[kind].length, 1);
    assert.equal(record.results.licenses[kind][0].license, null);
  }
  assert.ok(!JSON.stringify(record).includes("identity-fixture-marker"));
});

test("partial identity never promotes existing failed or unverified collection states", () => {
  const row = change("partial", { version: {}, vulnerabilities: vulnerable.vulnerabilities });
  for (const [extra, expected] of [
    [{ outcome: "failure" }, ["failed", "unknown"]],
    [{ commentContent: undefined }, ["completed", "unverified"]],
    [{ commentContent: "## Snapshot Warnings" }, ["completed", "unverified"]],
    [{ outcome: "failure", invalidLicenseChanges: licenses({ unresolved: [row] }) }, ["completed", "unverified"]],
  ]) {
    const record = summarize(tool, outputs([row], { vulnerableChanges: JSON.stringify([row]), ...extra }));
    assert.deepEqual([record.execution, record.coverage], expected);
    assert.equal(record.findings, "present");
    assert.equal(record.identityPartial, true);
    assert.equal(record.blocking, 1);
  }
});

test("malformed JSON and unknown outcomes use fixed errors without reflecting input", () => {
  const marker = "identity-fixture-marker";
  const malformed = summarize(tool, outputs([], { vulnerableChanges: '{"name":"' + marker + '",' }));
  assert.equal(malformed.error, "invalid action output: vulnerable-changes (invalid-json)");
  assert.deepEqual([malformed.execution, malformed.findings, malformed.coverage], ["failed", "unknown", "unknown"]);
  const unknown = summarize(tool, outputs([], { outcome: marker }));
  assert.equal(unknown.error, "action step outcome: unknown");
  assert.ok(!JSON.stringify([malformed, unknown]).includes(marker));
});

test("record artifacts and public summaries retain counts but never reflect unsafe identity or parser input", () => {
  const directory = mkdtempSync(join(tmpdir(), "akra-dependency-identity-"));
  const summary = join(directory, "summary.md");
  const log = console.log;
  const output = [];
  console.log = (text) => output.push(text);
  try {
    const marker = "identity-fixture-marker";
    const row = change("fixture", { version: "git+https://user:" + marker + "@example.invalid/repo.git#main" });
    const environment = {
      AKRA_CI_QUALITY_RESULTS: directory, GITHUB_STEP_SUMMARY: summary, REVIEW_OUTCOME: "success",
      REVIEW_DEPENDENCY_CHANGES: JSON.stringify([row]), REVIEW_VULNERABLE_CHANGES: "[]",
      REVIEW_INVALID_LICENSE_CHANGES: licenses({ unlicensed: [row] }), REVIEW_COMMENT_CONTENT: "# Dependency Review",
    };
    main(["record"], environment);
    assert.equal(process.exitCode, 0);
    main(["record"], { ...environment, REVIEW_VULNERABLE_CHANGES: '{"value":"' + marker + '",' });
    assert.equal(process.exitCode, 1);
    const recordsText = readFileSync(join(directory, "runs.jsonl"), "utf8");
    const summaryText = readFileSync(summary, "utf8");
    assert.ok(![recordsText, summaryText, ...output].some((text) => text.includes(marker)));
    const records = recordsText.trim().split("\n").map(JSON.parse);
    assert.equal(records[0].licenses.unlicensed, 1);
    assert.equal(records[0].findings, "present");
    assert.equal(records[0].identityPartial, true);
    assert.equal(records[0].coverage, "unverified");
    assert.equal(records[1].error, "invalid action output: vulnerable-changes (invalid-json)");
  } finally {
    console.log = log;
    process.exitCode = 0;
    rmSync(directory, { recursive: true, force: true });
  }
});


test("nested, malformed and over-depth URL encodings omit the field without dropping findings", () => {
  const marker = "identity-fixture-marker";
  const encode = (value, depth) => {
    for (let index = 0; index < depth; index += 1) value = encodeURIComponent(value);
    return value;
  };
  const credentialUrl = "git+https://user:" + marker + "@example.invalid/repo";
  const nestedRevision = "git+https://example.invalid/repo#" + credentialUrl;
  const cases = [
    ["double-encoded Git version", "version", encode(credentialUrl + "#" + "a".repeat(40), 2)],
    ["double-encoded unknown URL qualifier", "package_url",
      "pkg:npm/fixture@1.0.0?registry_url=" + encode("https://user:" + marker + "@example.invalid/repo", 2)],
    ["URL inside Git revision", "version", nestedRevision],
    ["encoded Git revision URL inside PURL", "package_url",
      "pkg:npm/fixture@1.0.0?vcs_url=" + encode(nestedRevision, 1)],
    ["leading-space malformed Git scheme", "version",
      " git+https:user:" + marker + "@example.invalid/repo.git#main"],
    ["invalid percent before encoded URL", "version",
      "prefix%ZZ " + encode("https://user:" + marker + "@example.invalid/repo", 1)],
    ["over-depth version", "version", encode(credentialUrl, 4)],
    ["over-depth PURL qualifier", "package_url",
      "pkg:npm/fixture?registry_url=" + encode(credentialUrl, 4)],
    ["encoded URL in Git revision", "version",
      "git+https://example.invalid/repo#" + encode(credentialUrl, 2)],
    ["nested encoded URL in subpath", "package_url", "pkg:npm/fixture#" + encode(credentialUrl, 2)],
    ["nested URL in repository path", "source_repository_url",
      "https://example.invalid/path/https://user:" + marker + "@example.invalid/repo"],
    ["encoded query in repository URL", "source_repository_url",
      "https://example.invalid/repo" + encode("?token=" + marker, 2)],
  ];
  for (const [label, field, value] of cases) {
    const row = change("fixture", { [field]: value, license: null });
    const record = summarize(tool, outputs([row], { invalidLicenseChanges: licenses({ unlicensed: [row] }) }));
    assert.equal(record.results.changes[0][field], null, label);
    assert.equal(record.results.changes[0].identityIssues.length, 1, label);
    assert.equal(record.results.changes[0].gitDeclaration, null, label);
    assert.deepEqual([record.execution, record.findings, record.coverage, record.identityPartial],
      ["completed", "present", "unverified", true], label);
    assert.deepEqual(record.changes, { added: 1, removed: 0 }, label);
    assert.deepEqual(record.licenses, { forbidden: 0, unresolved: 0, unlicensed: 1 }, label);
    assert.equal(record.results.licenses.unlicensed.length, 1, label);
    assert.equal(record.results.licenses.unlicensed[0].license, null, label);
    assert.equal(record.blocking, 0, label);
    assert.ok(!JSON.stringify(record).includes(marker), label);
  }
});

test("bounded validation-only decoding preserves safe versions, qualifier values and subpaths verbatim", () => {
  const encode = (value, depth) => {
    for (let index = 0; index < depth; index += 1) value = encodeURIComponent(value);
    return value;
  };
  const version = encode("release+한국어", 3);
  const package_url = "pkg:npm/%40scope/name@1.2.3?arch=x86_64&note=" + encode("release+한국어", 3)
    + "#" + encode("소스", 3) + "/lib";
  const source_repository_url = "https://example.invalid/" + encodeURIComponent("소스") + "/repo";
  const record = summarize(tool, outputs([change("safe", { version, package_url, source_repository_url })]));
  const row = record.results.changes[0];
  assert.equal(row.version, version);
  assert.equal(row.package_url, package_url);
  assert.equal(row.source_repository_url, source_repository_url);
  assert.equal(row.gitDeclaration, null);
  assert.deepEqual(row.identityIssues, []);
  assert.equal(record.identityPartial, false);
  assert.equal(record.coverage, "complete");
});


test("invalid action rows retain valid findings and never throw or claim complete coverage", () => {
  const valid = JSON.stringify([vulnerable]);
  const marker = "malformed-fixture-marker";
  const cases = [
    { dependencyChanges: "[null,{}]" },
    { vulnerableChanges: JSON.stringify([{ ...vulnerable, vulnerabilities: {} }, vulnerable]) },
    { vulnerableChanges: JSON.stringify([{ ...vulnerable, vulnerabilities: [null, ...vulnerable.vulnerabilities] }]) },
    { vulnerableChanges: JSON.stringify([{ ...vulnerable, vulnerabilities: [{ advisory_ghsa_id: "GHSA-demo", severity: marker }, ...vulnerable.vulnerabilities] }]) },
    { invalidLicenseChanges: JSON.stringify({ forbidden: [vulnerable], unresolved: {}, unlicensed: [null] }) },
    { dependencyChanges: "{bad json", deniedChanges: JSON.stringify([vulnerable]) },
    { commentContent: { content: marker } },
  ];
  for (const extra of cases) {
    const record = summarize(tool, outputs([vulnerable], { vulnerableChanges: valid, ...extra }));
    assert.equal(record.execution, "failed");
    assert.equal(record.coverage, "unknown");
    assert.equal(record.findings, "present");
    assert.equal(record.severities.high, 1);
    assert.ok(!JSON.stringify(record).includes(marker));
  }
  const absent = summarize(tool, outputs([{}]));
  assert.equal(absent.execution, "completed");
  assert.equal(absent.coverage, "unverified");
  assert.equal(absent.identityPartial, true);
  assert.ok(absent.results.changes[0].identityIssues.some(issue => issue.field === "name" && issue.reason === "missing"));
  const bad = summarize(tool, outputs([null]));
  assert.deepEqual([bad.execution, bad.findings, bad.coverage], ["failed", "unknown", "unknown"]);
});

test("record persists malformed nested output with independently observed findings", () => {
  const directory = mkdtempSync(join(tmpdir(), "akra-dependency-shapes-"));
  const log = console.log;
  console.log = () => {};
  try {
    main(["record"], {
      AKRA_CI_QUALITY_RESULTS: directory, REVIEW_OUTCOME: "success",
      REVIEW_DEPENDENCY_CHANGES: "[null]",
      REVIEW_VULNERABLE_CHANGES: JSON.stringify([vulnerable]),
      REVIEW_INVALID_LICENSE_CHANGES: licenses(),
      REVIEW_COMMENT_CONTENT: "# Dependency Review",
    });
    assert.equal(process.exitCode, 1);
    const record = JSON.parse(readFileSync(join(directory, "runs.jsonl"), "utf8").trim());
    assert.deepEqual([record.execution, record.findings, record.coverage, record.blocking], ["failed", "present", "unknown", 1]);
  } finally {
    console.log = log;
    process.exitCode = 0;
    rmSync(directory, { recursive: true, force: true });
  }
});
