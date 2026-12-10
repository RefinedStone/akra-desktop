import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fs from "node:fs";
import { syncBuiltinESMExports } from "node:module";
import { mkdtempSync, readFileSync, rmSync, truncateSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { boundEvidenceRecord, readSarifEvidence, RUST_METRICS, SARIF_LIMITS, summarizeSarifEvidence } from "./ci-quality-codeql-sarif.mjs";

const root = "/__akra_codeql_fixture__/repository";
const errorId = "rust/diagnostics/extraction-errors";
const metricIds = Object.values(RUST_METRICS);
const note = (artifactLocation, extra = {}) => ({ descriptor: { id: errorId, index: 0 },
  message: { text: "PRIVATE-MESSAGE-MARKER" },
  ...(artifactLocation ? { locations: [{ physicalLocation: { artifactLocation } }] } : {}), ...extra });
const run = (extra = {}) => ({ tool: { driver: { name: "CodeQL", semanticVersion: "2.27.6",
  notifications: [{ id: errorId }], rules: metricIds.map((id) => ({ id })) } },
  invocations: [{ executionSuccessful: true }], results: [], ...extra });
const input = (...runs) => ({ files: [{ log: { version: "2.1.0", runs } }], errors: [] });
const summarize = (value, options = {}) => summarizeSarifEvidence(value, { language: "rust", sourceRoot: root, ...options });
const withNotes = (notes, extra = {}) => run({ invocations: [{ executionSuccessful: true, toolExecutionNotifications: notes }], ...extra });
const metric = (index, value, extra = {}) => ({ rule: { id: metricIds[index], index }, value, ...extra });
const metricRun = (success = 12, errors = 0, extra = {}) => run({ properties: { metricResults: [metric(0, success), metric(1, errors)] }, ...extra });

test("selected official JavaScript SARIF keeps real descriptor/index/metric shapes and safe locations", () => {
  const directory = new URL("./fixtures/ci-quality-codeql/", import.meta.url);
  const provenance = JSON.parse(readFileSync(new URL("provenance.json", directory), "utf8"));
  const bytes = readFileSync(new URL(provenance.sanitized.file, directory));
  assert.equal(createHash("sha256").update(bytes).digest("hex"), provenance.sanitized.sha256);
  const log = JSON.parse(bytes);
  const evidence = summarize({ files: [{ log }], errors: [] }, { language: "javascript-typescript", sourceRoot: provenance.sanitized.sourceRoot });
  assert.equal(evidence.valid, true);
  assert.equal(evidence.codeqlVersion, "2.27.6");
  assert.equal(evidence.diagnostics.count, 5);
  assert.deepEqual(evidence.diagnostics.levels, { none: 5 });
  assert.deepEqual(Object.fromEntries(evidence.diagnostics.groups.map((group) => [group.descriptor, group.count])), provenance.sanitized.expected.notificationGroups);
  assert.deepEqual(evidence.diagnostics.locations.map((location) => location.path), ["src/fixture-000.js", "src/fixture-001.js", "src/fixture-001.js", "absolute-example.js"]);
  assert.equal(evidence.diagnostics.omittedLocations, 0);
  assert.equal(evidence.extraction.runs[0].metrics, null);
  assert.equal(evidence.coverage, "unknown");
  assert.equal(evidence.alertCount, 0);
  assert.ok(!JSON.stringify(evidence).includes("Sanitized upstream diagnostic"));
  // The observed JS numeric metric is not mislabeled as a Rust file count.
  assert.deepEqual(log.runs[0].properties.metricResults.map(({ value }) => value), [9, 9]);
  const outside = summarize({ files: [{ log }], errors: [] }, { language: "javascript-typescript", sourceRoot: "/another/repository" });
  assert.equal(outside.diagnostics.locations.length, 3);
  assert.equal(outside.diagnostics.faults.LOCATION_OUTSIDE_SOURCE, 1);
});

test("self-index, index-only references and -1 sentinels retain locations without treating self-index as a cycle", () => {
  const evidence = summarize(input(withNotes([
    note({ index: 0 }), note({ index: -1, uri: "src/한 글.rs", uriBaseId: "%SRCROOT%" }),
  ], { artifacts: [{ location: { index: 0, uri: "src/a.rs", uriBaseId: "%SRCROOT%" } }] })));
  assert.deepEqual(evidence.diagnostics.locations.map(({ path }) => path), ["src/a.rs", "src/한 글.rs"]);
  assert.equal(evidence.diagnostics.omittedLocations, 0);
});

test("URI/index conflicts, cycles, bad indices and bounded chains are omitted with fixed reason counts", () => {
  const artifacts = [
    { location: { index: 0, uri: "src/a.rs", uriBaseId: "%SRCROOT%" } },
    { location: { index: 2 } }, { location: { index: 1 } },
  ];
  const evidence = summarize(input(withNotes([
    note({ index: 0, uri: "src/b.rs", uriBaseId: "%SRCROOT%" }),
    note({ index: 1 }), note({ index: 200 }), note({ index: -2 }),
  ], { artifacts })));
  assert.equal(evidence.diagnostics.locations.length, 0);
  assert.equal(evidence.diagnostics.faults.LOCATION_CONFLICT, 1);
  assert.equal(evidence.diagnostics.faults.LOCATION_REFERENCE_CYCLE, 1);
  assert.equal(evidence.diagnostics.faults.LOCATION_INDEX_INVALID, 2);
  const chain = Array.from({ length: 1000 }, (_, index) => ({ location: index === 999
    ? { uri: "last.rs", index, uriBaseId: "%SRCROOT%" } : { index: index + 1 } }));
  const bounded = summarize(input(withNotes([note({ index: 0 })], { artifacts: chain })));
  assert.equal(bounded.diagnostics.faults.LOCATION_REFERENCE_LIMIT, 1);
});

test("strict URL handling converts in-root file URIs, including Windows, without opening reported files", () => {
  const evidence = summarize(input(withNotes([
    note({ uri: `file://${root}/src/good.rs` }),
    note({ uri: "src/encoded%20space.rs", uriBaseId: "%SRCROOT%" }),
  ])));
  assert.deepEqual(evidence.diagnostics.locations.map(({ path }) => path), ["src/good.rs", "src/encoded space.rs"]);
  const windows = summarize(input(withNotes([note({ uri: "file:///C:/repo/src/a.rs" })])), { sourceRoot: "C:\\repo" });
  assert.equal(windows.diagnostics.locations[0].path, "src/a.rs");
});

test("source root trailing separators keep POSIX and Windows directory boundaries", () => {
  const cases = [
    ["/", "file:///src/a.rs"],
    [root, "file://" + root + "/src/a.rs"],
    [root + "/", "file://" + root + "/src/a.rs"],
    [root + "////", "file://" + root + "/src/a.rs"],
    ["C:/", "file:///C:/src/a.rs"],
    ["C:\\", "file:///C:/src/a.rs"],
    ["C:/repo", "file:///C:/repo/src/a.rs"],
    ["C:/repo/", "file:///C:/repo/src/a.rs"],
    ["C:\\repo" + "\\".repeat(4), "file:///C:/repo/src/a.rs"],
    ["/safe///x/", "file:///safe///x/src/a.rs"],
    ["C:/safe///x////", "file:///C:/safe///x/src/a.rs"],
  ];
  for (const [sourceRoot, absolute] of cases) {
    for (const uri of ["src/a.rs", absolute]) {
      const evidence = summarize(input(withNotes([note({ uri })])), { sourceRoot });
      assert.deepEqual(evidence.diagnostics.locations.map(({ path }) => path), ["src/a.rs"], sourceRoot);
      assert.equal(evidence.diagnostics.omittedLocations, 0, sourceRoot);
    }
  }
});

test("empty, relative, UNC and traversal source roots remain unknown", () => {
  for (const sourceRoot of ["", "relative", "//server/share", "\\\\server\\share", "/safe/../x", "C:\\safe\\..\\x"]) {
    const evidence = summarize(input(withNotes([note({ uri: "src/a.rs" })])), { sourceRoot });
    assert.equal(evidence.diagnostics.locations.length, 0, sourceRoot);
    assert.equal(evidence.diagnostics.faults.LOCATION_SOURCE_ROOT_UNKNOWN, 1, sourceRoot);
  }
});

test("long internal separator runs stay in source roots while trailing runs are removed", () => {
  for (const prefix of ["/safe/", "C:/safe/"]) {
    const collapsed = "file://" + (prefix.startsWith("C:") ? "/" : "") + prefix + "x/src/b.rs";
    const internal = summarize(input(withNotes([
      note({ uri: "src/a.rs" }), note({ uri: collapsed }),
    ])), { sourceRoot: prefix + "/".repeat(4096) + "x" });
    assert.deepEqual(internal.diagnostics.locations.map(({ path }) => path), ["src/a.rs"]);
    assert.equal(internal.diagnostics.faults.LOCATION_OUTSIDE_SOURCE, 1);
    const trailing = summarize(input(withNotes([
      note({ uri: "src/a.rs" }), note({ uri: collapsed }),
    ])), { sourceRoot: prefix + "x" + "/".repeat(4096) });
    assert.deepEqual(trailing.diagnostics.locations.map(({ path }) => path), ["src/a.rs", "src/b.rs"]);
    assert.equal(trailing.diagnostics.omittedLocations, 0);
  }
});

test("outside roots, UNC, traversal, encoded separators, control bytes and unknown bases never leak", () => {
  const values = [
    { uri: "file:///outside/PRIVATE-PATH.rs" }, { uri: "file://server/share/PRIVATE-PATH.rs" },
    { uri: "../PRIVATE-PATH.rs", uriBaseId: "%SRCROOT%" }, { uri: "%2e%2e/PRIVATE-PATH.rs" },
    { uri: "src%2fPRIVATE-PATH.rs" }, { uri: "src%5cPRIVATE-PATH.rs" },
    { uri: "src/%00PRIVATE-PATH.rs" }, { uri: "src/PRIVATE-PATH\n.rs" },
    { uri: "src/%252e%252e/PRIVATE-PATH.rs" }, { uri: "src/PRIVATE-PATH.rs", uriBaseId: "PRIVATE-BASE" },
    { uri: "/absolute/PRIVATE-PATH.rs" }, { uri: "https://example.invalid/PRIVATE-PATH.rs" },
    { uri: "file:///outside/repository-sibling/PRIVATE-PATH.rs" }, { uri: "src/a.rs#PRIVATE-PATH" },
    { uri: "src/PRIVATE-PATH\u2028.rs" }, { uri: "src/PRIVATE-PATH\u2029.rs" },
    { uri: "src/PRIVATE-PATH" + String.fromCharCode(0xd800) + ".rs" }, { uri: "src/PRIVATE-PATH%ed%a0%80.rs" },
    { uri: "src/PRIVATE-PATH%E2%80%A8.rs" },
  ];
  const evidence = summarize(input(withNotes(values.map((value) => note(value)))));
  assert.equal(evidence.diagnostics.locations.length, 0);
  assert.equal(evidence.diagnostics.omittedLocations, values.length);
  assert.doesNotMatch(JSON.stringify(evidence), /PRIVATE-PATH|PRIVATE-BASE/);
  for (const sourceRoot of ["/repo\u2028bad", "/repo\u2029bad", "/repo" + String.fromCharCode(0xd800) + "bad"]) {
    const invalidRoot = summarize(input(withNotes([note({ uri: "src/a.rs" })])), { sourceRoot });
    assert.equal(invalidRoot.diagnostics.faults.LOCATION_SOURCE_ROOT_UNKNOWN, 1);
    assert.equal(invalidRoot.diagnostics.locations.length, 0);
  }
});

test("declared base chains stay inside the bound source root and contradictory SRCROOT is rejected", () => {
  const good = summarize(input(withNotes([note({ uri: "a.rs", uriBaseId: "SUB" })], {
    originalUriBaseIds: { SUB: { uri: "src/", uriBaseId: "%SRCROOT%" } },
  })));
  assert.equal(good.diagnostics.locations[0].path, "src/a.rs");
  for (const bases of [
    { "%SRCROOT%": { uri: "file:///elsewhere/" } },
    { A: { uri: "a/", uriBaseId: "B" }, B: { uri: "b/", uriBaseId: "A" } },
  ]) {
    const id = Object.hasOwn(bases, "%SRCROOT%") ? "%SRCROOT%" : "A";
    const result = summarize(input(withNotes([note({ uri: "a.rs", uriBaseId: id })], { originalUriBaseIds: bases })));
    assert.equal(result.diagnostics.locations.length, 0);
    assert.equal(result.diagnostics.faults.LOCATION_UNKNOWN_BASE, 1);
  }
});

test("driver/extension notifications and associated rules use their own tables; conflicts are unknown", () => {
  const custom = withNotes([
    note(null, { descriptor: { index: 0 }, associatedRule: { index: 0, toolComponent: { index: 0 } } }),
    note(null, { descriptor: { index: 0, toolComponent: { index: 0 } } }),
    note(null, { descriptor: { id: `${errorId}/macro`, index: 0 } }),
    note(null, { descriptor: { id: "rust/diagnostics/conflict", index: 0 } }),
    note(null, { descriptor: { index: 0, toolComponent: { guid: "PRIVATE-GUID" } } }),
    note(null, { descriptor: { id: "PRIVATE-ID", index: 0 } }),
  ]);
  custom.tool.extensions = [{ name: "codeql/rust-queries", notifications: [{ id: "rust/diagnostics/extension-note" }], rules: [{ id: "rust/example-rule" }] }];
  const evidence = summarize(input(custom));
  assert.equal(evidence.diagnostics.count, 6);
  assert.ok(evidence.diagnostics.groups.some((group) => group.descriptor === errorId && group.associatedRule === "rust/example-rule"));
  assert.ok(evidence.diagnostics.groups.some((group) => group.descriptor === "rust/diagnostics/extension-note"));
  assert.ok(evidence.diagnostics.groups.some((group) => group.descriptor === `${errorId}/macro`));
  assert.equal(evidence.diagnostics.groups.find((group) => group.descriptor === "unknown").count, 3);
  assert.doesNotMatch(JSON.stringify(evidence), /PRIVATE-ID|PRIVATE-GUID/);
});

test("missing levels use resolved descriptor configuration before the SARIF warning default", () => {
  const configured = withNotes([note(null), note(null, { level: "none" })]);
  configured.tool.driver.notifications[0].defaultConfiguration = { level: "error" };
  configured.results = [{ ruleId: metricIds[0], ruleIndex: 0, message: { text: "unused" } }];
  configured.tool.driver.rules[0].defaultConfiguration = { level: "error" };
  const evidence = summarize(input(configured));
  assert.deepEqual(evidence.diagnostics.levels, { error: 1, none: 1 });
  assert.deepEqual(evidence.levels, { error: 1 });
  assert.equal(evidence.extractionErrors, 1);
  assert.equal(evidence.coverage, "partial");
  assert.deepEqual(summarize(input(withNotes([note(null)]))).diagnostics.levels, { warning: 1 });
  const hierarchical = withNotes([note(null, { descriptor: { id: `${errorId}/macro` } })]);
  hierarchical.tool.driver.notifications[0].defaultConfiguration = { level: "error" };
  assert.deepEqual(summarize(input(hierarchical)).diagnostics.levels, { error: 1 });
});

test("descriptor index/id/GUID must name the same descriptor before a Rust metric becomes known", () => {
  const expected = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
  const other = "aaaaaaaa-bbbb-cccc-dddd-ffffffffffff";
  const valid = metricRun(8, 0);
  valid.tool.driver.rules[0].guid = expected;
  valid.properties.metricResults[0].rule.guid = expected.toUpperCase();
  assert.equal(summarize(input(valid)).extraction.runs[0].metrics.successfullyExtractedFiles.value, 8);
  for (const kind of ["different", "missing-metadata", "invalid-guid"]) {
    const value = structuredClone(valid);
    if (kind === "different") value.properties.metricResults[0].rule.guid = other;
    if (kind === "missing-metadata") delete value.tool.driver.rules[0].guid;
    if (kind === "invalid-guid") value.properties.metricResults[0].rule.guid = "PRIVATE-GUID";
    value.properties.metricResults.push(metric(0, 8));
    const evidence = summarize(input(value));
    assert.equal(evidence.extraction.runs[0].metrics.successfullyExtractedFiles.value, null, kind);
    assert.equal(evidence.extraction.runs[0].metrics.successfullyExtractedFiles.reason, "invalid", kind);
    assert.doesNotMatch(JSON.stringify(evidence), /PRIVATE-GUID/);
  }
  const only = summarize(input(withNotes([note(null, { descriptor: { guid: expected } })])));
  assert.equal(only.diagnostics.groups[0].descriptor, "unknown");
});

test("unsupported configuration overrides cannot silently downgrade missing levels or establish complete input", () => {
  for (const field of ["notificationConfigurationOverrides", "ruleConfigurationOverrides"]) {
    const value = withNotes([note(null)]);
    value.invocations[0][field] = [{ descriptor: { index: 0 }, configuration: { level: "error" } }];
    const evidence = summarize(input(value));
    assert.equal(evidence.valid, false);
    assert.ok(evidence.errors.includes("SARIF_CONFIGURATION_UNSUPPORTED"));
    assert.deepEqual(evidence.diagnostics.levels, { unknown: 1 });
    assert.equal(evidence.diagnostics.count, null);
  }
});

test("pass/review/informational results are counted separately from fail results", () => {
  const evidence = summarize(input(run({ results: [
    { ruleId: "rust/example", kind: "pass" }, { ruleId: "rust/example", kind: "review" },
    { ruleId: "rust/example", kind: "informational" }, { ruleId: "rust/example" },
  ] })));
  assert.equal(evidence.resultCount, 4);
  assert.equal(evidence.alertCount, 1);
  assert.equal(evidence.nonAlertResultCount, 3);
  assert.deepEqual(evidence.levels, { warning: 1 });
  const malformed = summarize(input(run({ results: [{ ruleId: "rust/example", kind: "pass", level: "error" }] })));
  assert.equal(malformed.valid, false);
  assert.ok(malformed.errors.includes("SARIF_RESULT_LEVEL_INVALID"));
  assert.equal(malformed.alertCount, null);
  const invalidKind = summarize(input(run({ results: [{ ruleId: "rust/example", kind: null }] })));
  assert.ok(invalidKind.errors.includes("SARIF_RESULT_KIND_INVALID"));
});

test("unresolved diagnostic descriptor keeps exact note counts but cannot establish complete Rust extraction", () => {
  const value = metricRun(10, 0, { invocations: [{ executionSuccessful: true,
    toolExecutionNotifications: [note(null, { level: "none", descriptor: { id: errorId, index: 0,
      guid: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee" } })],
  }] });
  const evidence = summarize(input(value));
  assert.equal(evidence.valid, true);
  assert.equal(evidence.countsComplete, true);
  assert.equal(evidence.diagnostics.count, 1);
  assert.equal(evidence.descriptorReferencesComplete, false);
  assert.equal(evidence.coverage, "unknown");
  assert.equal(evidence.extraction.runs[0].metrics.successfullyExtractedFiles.value, 10);
});

test("only the two Rust scalar value fields are file metrics; absent is unknown and baseline is not value", () => {
  const complete = summarize(input(metricRun(18, 0)));
  assert.equal(complete.coverage, "complete");
  assert.equal(complete.extraction.runs[0].metrics.successfullyExtractedFiles.value, 18);
  assert.equal(complete.extraction.runs[0].metrics.filesExtractedWithErrors.value, 0);
  assert.equal(summarize(input(metricRun(18, 2))).coverage, "partial");
  const missing = summarize(input(run()));
  assert.equal(missing.coverage, "unknown");
  assert.equal(missing.extraction.runs[0].metrics.successfullyExtractedFiles.value, null);
  const baseline = summarize(input(run({ properties: { metricResults: [{ rule: { id: metricIds[0], index: 0 }, baseline: 500 }] } })));
  assert.equal(baseline.extraction.runs[0].metrics.successfullyExtractedFiles.value, null);
  assert.equal(baseline.extraction.runs[0].metrics.successfullyExtractedFiles.reason, "invalid");
});

test("Rust metrics reject invalid values, contradictory IDs and conflicting duplicates without summing runs", () => {
  for (const value of [null, "4", -1, 1.5, Number.MAX_SAFE_INTEGER + 1]) {
    const evidence = summarize(input(metricRun(value, 0)));
    assert.equal(evidence.extraction.runs[0].metrics.successfullyExtractedFiles.value, null);
  }
  for (const rows of [[metric(0, 4), metric(0, 5)], [metric(0, 4), metric(0, null), metric(0, 4)],
    [metric(0, 4, { ruleId: metricIds[1] })]]) {
    const evidence = summarize(input(run({ properties: { metricResults: rows } })));
    assert.equal(evidence.extraction.runs[0].metrics.successfullyExtractedFiles.value, null);
  }
  const equal = summarize(input(run({ properties: { metricResults: [metric(0, 4), metric(0, 4), metric(1, 0)] } })));
  assert.equal(equal.extraction.runs[0].metrics.successfullyExtractedFiles.value, 4);
  const multiple = summarize(input(metricRun(4, 1), metricRun(9, 0)));
  assert.deepEqual(multiple.extraction.runs.map(({ metrics }) => metrics.successfullyExtractedFiles.value), [4, 9]);
  assert.equal(multiple.coverage, "partial");
  assert.equal(Object.hasOwn(multiple.extraction, "total"), false);
});

test("input limits mark counts unknown while output sampling retains complete counts and prioritizes errors", () => {
  const cases = [
    input(...Array.from({ length: 9 }, () => run())),
    input(run({ invocations: Array.from({ length: 17 }, () => ({ executionSuccessful: true })) })),
    input(run({ artifacts: Array.from({ length: 100_000 }, () => ({})), results: [{}] })),
    input(run({ properties: { metricResults: Array.from({ length: 129 }, () => metric(0, 1)) } })),
  ];
  for (const value of cases) {
    const evidence = summarize(value);
    assert.equal(evidence.valid, false);
    assert.ok(evidence.errors.includes("SARIF_INPUT_LIMIT"));
    assert.equal(evidence.alertCount, null);
    assert.equal(evidence.diagnostics.count, null);
  }
  const notes = Array.from({ length: 300 }, (_, index) => note({ uri: `src/file-${index}.rs` }, { level: "none" }));
  notes.push(note({ uri: "src/last-error.rs" }, { level: "error" }));
  const sampled = boundEvidenceRecord(summarize(input(withNotes(notes))));
  assert.equal(sampled.diagnostics.count, 301);
  assert.equal(sampled.diagnostics.locations.length, 200);
  assert.equal(sampled.diagnostics.locations[0].path, "src/last-error.rs");
  assert.equal(sampled.diagnostics.sampledOutLocations, 101);
  assert.equal(sampled.countsComplete, true);
  assert.equal(sampled.outputDetailsTruncated, true);
});

test("descriptor and notification quotas share one input budget", () => {
  const value = withNotes([note(null)]);
  value.tool.driver.rules = [];
  value.tool.driver.notifications = Array.from({ length: 50_000 }, (_, index) => ({ id: `rust/diagnostics/id-${index}` }));
  const evidence = summarize(input(value));
  assert.equal(evidence.valid, false);
  assert.ok(evidence.errors.includes("SARIF_INPUT_LIMIT"));
  assert.equal(evidence.diagnostics.observedCount, 0);
});

test("full public record stays under 256 KiB after detail trimming, preserving aggregate counts", () => {
  const notes = Array.from({ length: 256 }, (_, index) => note({ uri: `src/${"p".repeat(450)}-${index}.rs` }, {
    descriptor: { id: `rust/${"d".repeat(175)}-${index}`, index: -1 },
    associatedRule: { id: `rust/${"r".repeat(175)}-${index}`, index: -1 }, level: "error",
  }));
  const record = boundEvidenceRecord(summarize(input(withNotes(notes))));
  assert.equal(record.diagnostics.count, 256);
  assert.equal(record.diagnostics.levels.error, 256);
  assert.ok(Buffer.byteLength(JSON.stringify(record)) <= SARIF_LIMITS.recordBytes);
  assert.equal(record.outputDetailsTruncated, true);
});

test("messages/snippets/attributes/command/env and unsafe descriptor/version strings never enter evidence", () => {
  const value = withNotes([note({ uri: "src/a.rs" }, {
    message: { text: "PRIVATE-MESSAGE-MARKER" }, attributes: { secret: "PRIVATE-ATTRIBUTE-MARKER" },
    descriptor: { id: "PRIVATE-DESCRIPTOR-MARKER" }, level: "PRIVATE-LEVEL-MARKER",
  })]);
  value.tool.driver.semanticVersion = "PRIVATE-VERSION-MARKER";
  value.invocations[0].commandLine = "PRIVATE-COMMAND-MARKER";
  value.invocations[0].environmentVariables = { KEY: "PRIVATE-ENV-MARKER" };
  value.invocations[0].toolExecutionNotifications[0].locations[0].physicalLocation.region = { startLine: 4, startColumn: 2, snippet: { text: "PRIVATE-SNIPPET-MARKER" } };
  const evidence = summarize(input(value));
  assert.doesNotMatch(JSON.stringify(evidence), /PRIVATE-/);
  assert.equal(evidence.codeqlVersion, null);
  assert.deepEqual([evidence.diagnostics.locations[0].line, evidence.diagnostics.locations[0].column], [4, 2]);
});

test("mixed or missing CLI versions remain per-run uncertainty, not the first observed version", () => {
  const missing = run(); delete missing.tool.driver.semanticVersion;
  const partial = summarize(input(run(), missing));
  assert.equal(partial.codeqlVersion, null);
  assert.equal(partial.unknownCodeqlVersionRuns, 1);
  assert.deepEqual(partial.codeqlVersions, ["2.27.6"]);
  const different = run(); different.tool.driver.semanticVersion = "2.27.5";
  const multiple = summarize(input(run(), different));
  assert.equal(multiple.codeqlVersion, null);
  assert.deepEqual(multiple.codeqlVersions, ["2.27.5", "2.27.6"]);
});

test("bounded file reader retains valid sibling diagnostics and hashes without filenames or parse errors", () => {
  const directory = mkdtempSync(join(tmpdir(), "codeql-evidence-"));
  try {
    const good = JSON.stringify({ version: "2.1.0", runs: [withNotes([note({ uri: "src/a.rs" })])] });
    writeFileSync(join(directory, "a.sarif"), good);
    writeFileSync(join(directory, "PRIVATE-FILENAME.sarif"), "{PRIVATE-PARSE-TEXT");
    const read = readSarifEvidence(directory);
    const evidence = summarize(read);
    assert.equal(evidence.valid, false);
    assert.equal(evidence.diagnostics.observedCount, 1);
    assert.equal(evidence.diagnostics.count, null);
    assert.equal(read.files.find((file) => file.log).sha256, createHash("sha256").update(good).digest("hex"));
    assert.doesNotMatch(JSON.stringify(evidence), /PRIVATE-|\.sarif/);
    assert.ok(read.errors.includes("SARIF_JSON_INVALID"));
  } finally { rmSync(directory, { recursive: true, force: true }); }
});

test("file byte/file-count/depth limits and absent directory fail with fixed codes", () => {
  const directory = mkdtempSync(join(tmpdir(), "codeql-evidence-limits-"));
  try {
    const file = join(directory, "a.sarif");
    writeFileSync(file, "{}"); truncateSync(file, SARIF_LIMITS.fileBytes + 1);
    assert.ok(readSarifEvidence(directory).errors.includes("SARIF_BYTE_LIMIT"));
    writeFileSync(file, "[".repeat(1000) + "0" + "]".repeat(1000));
    assert.ok(readSarifEvidence(directory).errors.includes("SARIF_JSON_INVALID"));
    for (let index = 0; index < 5; index += 1) writeFileSync(join(directory, `f${index}.sarif`), "{}");
    assert.ok(readSarifEvidence(directory).errors.includes("SARIF_FILE_LIMIT"));
    assert.deepEqual(readSarifEvidence(join(directory, "missing")).errors, ["SARIF_MISSING"]);
  } finally { rmSync(directory, { recursive: true, force: true }); }
});

test("changed files debit actual reads and nonblocking open permits post-open type checks", (context) => {
  const directory = mkdtempSync(join(tmpdir(), "codeql-read-budget-"));
  const fstat = fs.fstatSync, read = fs.readSync, open = fs.openSync;
  let statCalls = 0, bytesRead = 0;
  const openFlags = [];
  try {
    const bytes = Buffer.alloc(12 * 1024 * 1024, 32); bytes.write("{}");
    for (let index = 0; index < 4; index += 1) writeFileSync(join(directory, `${index}.sarif`), bytes);
    // Real reads, deterministic post-read identity fault: no timing-dependent filesystem race.
    context.mock.method(fs, "fstatSync", (fd) => { const stat = fstat(fd); if (++statCalls % 2 === 0) stat.mtimeMs += 1; return stat; });
    context.mock.method(fs, "readSync", (...args) => { const count = read(...args); bytesRead += count; return count; });
    context.mock.method(fs, "openSync", (...args) => { openFlags.push(args[1]); return open(...args); });
    syncBuiltinESMExports();
    const evidence = readSarifEvidence(directory);
    assert.ok(evidence.errors.includes("SARIF_FILE_CHANGED"));
    assert.ok(evidence.errors.includes("SARIF_BYTE_LIMIT"));
    assert.equal(bytesRead, 24 * 1024 * 1024);
    assert.ok(bytesRead <= SARIF_LIMITS.totalBytes);
    assert.equal(evidence.files.reduce((sum, file) => sum + file.consumedBytes, 0), bytesRead);
    for (const flags of openFlags) assert.equal(flags & (fs.constants.O_NONBLOCK ?? 0), fs.constants.O_NONBLOCK ?? 0);
  } finally {
    context.mock.restoreAll(); syncBuiltinESMExports();
    rmSync(directory, { recursive: true, force: true });
  }
});


test("zero successful Rust extraction does not establish complete coverage", () => {
  const zero = summarize(input(metricRun(0, 0)));
  assert.equal(zero.valid, true);
  assert.equal(zero.coverage, "unknown");
  assert.equal(zero.extraction.runs[0].metrics.successfullyExtractedFiles.value, 0);
  assert.equal(zero.extraction.runs[0].metrics.successfullyExtractedFiles.status, "known");
  assert.equal(summarize(input(metricRun(8, 0), metricRun(0, 0))).coverage, "unknown");
  assert.equal(summarize(input(metricRun(0, 2))).coverage, "partial");
  assert.equal(summarize(input(metricRun(8, 0))).coverage, "complete");
});

test("malformed explicit alert or notification levels cannot establish complete evidence", () => {
  const bad = "PRIVATE-LEVEL-MARKER";
  const alert = summarize(input(metricRun(8, 0, { results: [{ ruleId: "rust/example", level: bad }] })));
  assert.equal(alert.valid, false);
  assert.equal(alert.coverage, "unknown");
  assert.equal(alert.alertCount, null);
  assert.equal(alert.observedAlertCount, 1);
  assert.deepEqual(alert.levels, { unknown: 1 });
  assert.ok(alert.errors.includes("SARIF_RESULT_LEVEL_INVALID"));
  const diagnostic = summarize(input(metricRun(8, 0, { invocations: [{ executionSuccessful: true,
    toolExecutionNotifications: [note(null, { level: bad })] }] })));
  assert.equal(diagnostic.valid, false);
  assert.equal(diagnostic.coverage, "unknown");
  assert.ok(diagnostic.errors.includes("SARIF_NOTIFICATION_LEVEL_INVALID"));
  assert.equal(diagnostic.diagnostics.observedCount, 1);
  assert.doesNotMatch(JSON.stringify([alert, diagnostic]), /PRIVATE-LEVEL-MARKER/);
});
