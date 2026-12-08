import assert from "node:assert/strict";
import { test } from "node:test";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { appendRunRecord, collector, findTool, isMain, loadPolicy, option, requireArgument, selfTestBinary, stepExitCode,
  writeStepSummary } from "./ci-quality-cli.mjs";

test("the checked-in policy loads and each wrapper finds its own entry", () => {
  const policy = loadPolicy();
  assert.equal(findTool(policy, "zizmor").id, "zizmor");
  assert.throws(() => findTool(policy, "no-such-tool"), /the policy has no no-such-tool entry/);
});

test("advisory findings pass, tool failures fail, enforced mode fails only on blocking findings", () => {
  const advisory = { mode: "advisory" };
  const enforced = { mode: "enforced" };
  assert.equal(stepExitCode(advisory, { execution: "completed", findings: "present" }), 0);
  assert.equal(stepExitCode(advisory, { execution: "failed", findings: "unknown" }), 1);
  assert.equal(stepExitCode(enforced, { execution: "completed", findings: "present" }), 1);
  assert.equal(stepExitCode(enforced, { execution: "completed", findings: "none" }), 0);
  assert.equal(stepExitCode(enforced, { execution: "completed", findings: "present" }, false), 0);
});

test("run records and the step summary go where the environment points", () => {
  const directory = mkdtempSync(join(tmpdir(), "akra-quality-cli-"));
  try {
    const environment = { AKRA_CI_QUALITY_RESULTS: join(directory, "results"), GITHUB_STEP_SUMMARY: join(directory, "summary.md") };
    appendRunRecord({ tool: "a" }, environment);
    appendRunRecord({ tool: "b" }, environment);
    writeStepSummary("### a", environment);
    assert.equal(readFileSync(join(directory, "results", "runs.jsonl"), "utf8"), '{"tool":"a"}\n{"tool":"b"}\n');
    assert.equal(readFileSync(join(directory, "summary.md"), "utf8"), "### a\n");
    writeStepSummary("ignored", {});
  } finally { rmSync(directory, { recursive: true, force: true }); }
});

test("arguments: flag values, required values, the self-test binary path and the output collector", () => {
  assert.equal(option(["scan", "--base", "abc"], "--base"), "abc");
  assert.equal(option(["scan"], "--base"), undefined);
  assert.equal(requireArgument("x", "usage"), "x");
  assert.throws(() => requireArgument(undefined, "usage: install <directory>"), /usage: install <directory>/);
  // Expected path built with the platform rules, so the test also holds on Windows.
  const bin = join(tmpdir(), "bin");
  assert.equal(selfTestBinary(bin, "tool"), join(resolve(bin), "tool"));
  assert.throws(() => selfTestBinary(undefined, "tool"), /usage: self-test <bin-directory>/);
  const out = collector();
  out.stream.write("a");
  out.stream.write("b");
  assert.equal(out.text(), "ab");
});

test("isMain is true only for the module that node started", () => {
  assert.equal(isMain(pathToFileURL(process.argv[1]).href), true);
  assert.equal(isMain(pathToFileURL(join(tmpdir(), "not-the-entry.mjs")).href), false);
});
