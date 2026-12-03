import assert from "node:assert/strict";
import { test } from "node:test";
import { existsSync, readFileSync } from "node:fs";
import { PassThrough } from "node:stream";
import { classifyExit, comparePairs, evaluateBudget, markdown, observe, policyDigest, runTool, validateDispatch, validatePairs, validatePolicy } from "./ci-quality-bench.mjs";
import { summarizeWorkflow } from "./ci-performance.mjs";

const policy = JSON.parse(readFileSync(new URL("./ci-quality-policy.json", import.meta.url), "utf8"));
const enabled = { id: "fixture", mode: "advisory", placement: "fast", version: "1.0.0", pin: "a".repeat(40),
  timeoutSeconds: 5, output: "public", exitCodes: { clean: [0], findings: [1] },
  approval: { by: "owner", date: "2026-12-02", reference: "#3094" } };
const sink = () => {
  const stream = new PassThrough();
  const chunks = [];
  stream.on("data", (chunk) => chunks.push(chunk));
  return { stream, text: () => Buffer.concat(chunks).toString() };
};

test("the checked-in policy is valid and every enabled tool is advisory with an approval record", () => {
  validatePolicy(policy);
  assert.equal(policy.tools.length, 12);
  for (const tool of policy.tools.filter((entry) => entry.mode !== "disabled")) {
    assert.equal(tool.mode, "advisory", tool.id);
    assert.ok(tool.approval?.reference, tool.id);
  }
  assert.equal(policy.budgets.status, "proposed");
  assert.equal(policy.tools.find((tool) => tool.id === "gitleaks").output, "sensitive");
});

test("enabling a tool needs approval, version, pin, timeout and disjoint exit codes", () => {
  const withTool = (tool) => ({ ...policy, tools: [tool] });
  validatePolicy(withTool(enabled));
  assert.throws(() => validatePolicy(withTool({ ...enabled, approval: null })), /approval/);
  assert.throws(() => validatePolicy(withTool({ ...enabled, pin: "v1" })), /pin/);
  assert.throws(() => validatePolicy(withTool({ ...enabled, version: null })), /version/);
  assert.throws(() => validatePolicy(withTool({ ...enabled, exitCodes: null })), /exit codes/);
  assert.throws(() => validatePolicy(withTool({ ...enabled, exitCodes: { clean: [0], findings: [0] } })), /disjoint/);
  assert.throws(() => validatePolicy(withTool({ ...enabled, mode: "on" })), /mode/);
  assert.throws(() => validatePolicy({ ...policy, tools: [enabled, enabled] }), /duplicate/);
});

test("a settings tool needs approval, a config path and benchmark: false, but no binary pin", () => {
  const settings = { id: "dependabot", mode: "advisory", placement: "settings", output: "public", config: ".github/dependabot.yml",
    benchmark: false, version: null, pin: null, exitCodes: null, approval: { by: "owner", date: "2026-12-03", reference: "#3101" } };
  const withTool = (tool) => ({ ...policy, tools: [tool] });
  validatePolicy(withTool(settings));
  assert.throws(() => validatePolicy(withTool({ ...settings, approval: null })), /approval/);
  assert.throws(() => validatePolicy(withTool({ ...settings, config: "" })), /config path/);
  assert.throws(() => validatePolicy(withTool({ ...settings, benchmark: undefined })), /benchmark: false/);
  assert.throws(() => validatePolicy(withTool({ ...settings, mode: "enforced" })), /only be advisory/);
  for (const config of ["/etc/dependabot.yml", "C:\\x.yml", "../outside.yml", ".github/../../x.yml"]) {
    assert.throws(() => validatePolicy(withTool({ ...settings, config })), /repository-relative/, config);
  }
  // Only the settings placement skips the binary rules.
  assert.throws(() => validatePolicy(withTool({ ...settings, placement: "fast" })), /version/);
  // The checked-in config of every enabled settings tool exists.
  for (const tool of policy.tools.filter((entry) => entry.placement === "settings" && entry.mode !== "disabled")) {
    assert.ok(existsSync(new URL(`../${tool.config}`, import.meta.url)), tool.config);
  }
});

test("policy digest is stable for key order and changes with content", () => {
  assert.equal(policyDigest({ a: 1, b: [1, 2] }), policyDigest({ b: [1, 2], a: 1 }));
  assert.notEqual(policyDigest(policy), policyDigest({ ...policy, schemaVersion: 2 }));
});

test("exit mapping keeps execution, findings, coverage and publish separate", () => {
  assert.deepEqual(classifyExit(enabled, { exitCode: 0 }),
    { execution: "completed", findings: "none", coverage: "unverified", publish: "not-attempted" });
  assert.equal(classifyExit(enabled, { exitCode: 1 }).findings, "present");
  assert.equal(classifyExit(enabled, { exitCode: 1 }).execution, "completed");
  for (const failure of [{ exitCode: 2 }, { exitCode: null, timedOut: true }, { exitCode: 0, cancelled: true },
    { exitCode: null, spawnError: "ENOENT" }]) {
    const state = classifyExit(enabled, failure);
    assert.notEqual(state.execution, "completed");
    assert.equal(state.findings, "unknown");
  }
});

test("a disabled tool is never started", async () => {
  let started = 0;
  const record = await runTool({ ...enabled, mode: "disabled" }, "never", [], { spawnCommand: () => { started += 1; } });
  assert.equal(started, 0);
  assert.equal(record.execution, "disabled");
});

test("public tool output is forwarded; sensitive tool output is only counted", async () => {
  const script = ["-e", "process.stdout.write('ghp_fixtureSecretValue'); process.stderr.write('detail'); process.exit(1)"];
  for (const output of ["public", "sensitive"]) {
    const out = sink();
    const err = sink();
    const record = await runTool({ ...enabled, output }, process.execPath, script, { stdout: out.stream, stderr: err.stream });
    assert.equal(record.execution, "completed");
    assert.equal(record.findings, "present");
    assert.equal(record.outputBytes, 28);
    assert.equal(out.text().includes("ghp_fixtureSecretValue"), output === "public");
    assert.equal(err.text().includes("detail"), output === "public");
    assert.ok(!JSON.stringify(record).includes("ghp_fixture"));
  }
});

test("timeout and missing executable are failures, not clean results", async () => {
  const quiet = { stdout: sink().stream, stderr: sink().stream };
  const slow = await runTool({ ...enabled, timeoutSeconds: 1 }, process.execPath, ["-e", "setTimeout(() => {}, 10000)"], quiet);
  assert.equal(slow.execution, "timeout");
  assert.equal(slow.findings, "unknown");
  const missing = await runTool({ ...enabled, output: "sensitive" }, "akra-no-such-tool-fixture", [], quiet);
  assert.equal(missing.execution, "failed");
  assert.equal(missing.spawnError, "ENOENT");
});

test("a background child left by the tool does not extend the run or turn it into a timeout", async (t) => {
  if (process.platform === "win32") return t.skip("POSIX process groups");
  const quiet = { stdout: sink().stream, stderr: sink().stream };
  const started = Date.now();
  const record = await runTool({ ...enabled, timeoutSeconds: 3 }, "sh", ["-c", "sleep 6 & exit 0"], quiet);
  assert.equal(record.execution, "completed");
  assert.ok(Date.now() - started < 2500, "the run waited for the leftover child");
});

test("output written right before exit is read in full", async () => {
  const out = sink();
  const size = 4 * 1024 * 1024;
  const script = ["-e", `process.stdout.write("x".repeat(${size}), () => process.exit(0))`];
  const record = await runTool(enabled, process.execPath, script, { stdout: out.stream, stderr: sink().stream });
  assert.equal(record.execution, "completed");
  assert.equal(record.outputBytes, size);
  assert.equal(out.text().length, size);
});

test("a pipe held open outside the tool's process group is a failure, not a partial result", async (t) => {
  if (process.platform === "win32") return t.skip("POSIX process groups");
  // The grandchild starts its own process group, so the group kill cannot reach it.
  const escape = "require('child_process').spawn(process.execPath, ['-e', 'setTimeout(() => {}, 3000)'], { detached: true, stdio: 'inherit' }).unref()";
  const record = await runTool(enabled, process.execPath, ["-e", escape], { stdout: sink().stream, stderr: sink().stream, drainMs: 200 });
  assert.equal(record.execution, "failed");
  assert.equal(record.findings, "unknown");
  assert.equal(record.error, "output not drained");
});

test("a tool that ignores SIGTERM is killed after the grace period", async (t) => {
  if (process.platform === "win32") return t.skip("POSIX signals");
  const quiet = { stdout: sink().stream, stderr: sink().stream };
  const started = Date.now();
  const record = await runTool({ ...enabled, timeoutSeconds: 1 }, "sh", ["-c", "trap '' TERM; sleep 8"], { ...quiet, killGraceMs: 200 });
  assert.equal(record.execution, "timeout");
  assert.ok(Date.now() - started < 4000, "SIGKILL was not sent");
});

const binding = { sourceSha: "a".repeat(40), sourceTree: "b".repeat(40), baseSha: "c".repeat(40), harnessRevision: "d".repeat(40),
  policyDigest: "sha256:e", runnerImage: "ubuntu24", runnerImageVersion: "20261201.1", architecture: "X64", toolchain: "1.95.0" };
const side = (pairId, mode, seconds, extra = {}) => ({ measurementVersion: 2, pairId, mode, scenario: "workflow", cacheCohort: "cold", tool: "fixture",
  order: "AB", outcome: "success", binding, cacheNamespace: `${pairId}-${mode}`, metrics: { seconds },
  evidence: { runId: 1, attempt: 1 }, ...extra });
const pair = (id, a, b, extra = {}) => [side(id, "A", a, extra), side(id, "B", b, extra)];

test("pairs with a different source, policy, runner, scenario or shared cold cache are rejected", () => {
  assert.equal(validatePairs(pair("p1", 10, 12)).length, 1);
  for (const field of ["sourceSha", "sourceTree", "policyDigest", "runnerImageVersion", "toolchain"]) {
    const [a, b] = pair("p1", 10, 12);
    assert.throws(() => validatePairs([a, { ...b, binding: { ...binding, [field]: "other" } }]), new RegExp(field));
  }
  const [a, b] = pair("p1", 10, 12);
  assert.throws(() => validatePairs([a, { ...b, scenario: "docs" }]), /scenario/);
  assert.throws(() => validatePairs([a, { ...b, cacheNamespace: a.cacheNamespace }]), /cache namespace/);
  assert.throws(() => validatePairs([a, { ...b, mode: "A" }]), /exactly two/);
  assert.throws(() => validatePairs([a, b, { ...b, mode: "C" }]), /exactly two/);
  assert.throws(() => validatePairs([{ ...a, binding: { ...binding, baseSha: "" } }, b]), /binding.baseSha/);
  assert.throws(() => validatePairs([{ ...a, order: "x" }, b]), /order/);
  assert.throws(() => validatePairs([a, { ...b, order: "BA" }]), /same order/);
  assert.throws(() => validatePairs([{ ...a, cacheCohort: "warm", cacheNamespace: "w" }, { ...b, cacheCohort: "warm", cacheNamespace: "w" }]), /verified shared cache/);
  assert.throws(() => validatePairs([{ ...a, measurementVersion: undefined }, b]), /legacy measurement/);
});

test("paired deltas keep failed, cancelled and missing pairs in the denominator", () => {
  const observations = [
    ...pair("p1", 10, 13), ...pair("p2", 20, 21, { order: "BA" }), ...pair("p3", 10, 30),
    side("p4", "A", 10), side("p4", "B", null, { outcome: "cancelled" }),
    side("p5", "A", 10), side("p5", "B", null, { outcome: "missing" }),
    side("p6", "A", null), side("p6", "B", 11),
    // The B run never produced an observation: the pair stays as missing.
    side("p7", "A", 10),
  ];
  const [group] = comparePairs(observations, { minimumPairs: 5 }).groups;
  assert.equal(group.pairs, 7);
  assert.equal(group.completePairs, 4);
  assert.equal(group.outcomes.cancelled, 1);
  assert.equal(group.outcomes.missing, 2);
  assert.deepEqual(group.order, { AB: 6, BA: 1 });
  assert.equal(group.insufficient, true);
  const seconds = group.metrics.seconds;
  assert.equal(seconds.missingInCompletePairs, 1);
  assert.deepEqual(seconds.delta.raw, [3, 1, 20]);
  assert.equal(seconds.delta.median, 3);
  assert.equal(seconds.delta.p90, 20);
  assert.equal(seconds.smallSample, true);
});

test("unverified warm cohorts are refused and a zero baseline has no relative change", () => {
  const warm = pair("w1", 10, 11, { cacheCohort: "warm", cacheNamespace: "prewarmed" });
  assert.throws(() => comparePairs([...pair("c1", 0, 5), ...warm], { minimumPairs: 1 }), /verified shared cache/);
  const [group] = comparePairs(pair("c1", 0, 5), { minimumPairs: 1 }).groups;
  assert.equal(group.metrics.seconds.relativeMedian, null);
});

test("budget check uses the larger of absolute and relative limits and refuses empty samples", () => {
  const result = (deltaP90, baselineP90, samples = 5) => ({ delta: { p90: deltaP90, samples }, baseline: { p90: baselineP90 } });
  assert.equal(evaluateBudget(result(30, 100), { seconds: 30, ratio: 0.05 }), "within");
  assert.equal(evaluateBudget(result(31, 100), { seconds: 30, ratio: 0.05 }), "over");
  assert.equal(evaluateBudget(result(45, 1000), { seconds: 30, ratio: 0.05 }), "within");
  assert.equal(evaluateBudget(result(null, null, 0), { seconds: 30 }), "insufficient");
});

test("markdown summary names insufficient and small samples", () => {
  const text = markdown(comparePairs(pair("p1", 10, 12), { minimumPairs: 5 }));
  assert.match(text, /insufficient pairs/);
  assert.match(text, /n<10/);
});

test("the collector measures Dev Gate and gate-less workflows, keeping CI Gate as default", () => {
  const job = (name, start, end) => ({ name, started_at: start, completed_at: end, status: "completed", conclusion: "success", steps: [] });
  const run = { run_started_at: "2026-12-02T00:00:00Z", status: "completed" };
  const jobs = [job("Plan", "2026-12-02T00:00:00Z", "2026-12-02T00:01:00Z"), job("Dev Gate", "2026-12-02T00:01:00Z", "2026-12-02T00:01:30Z")];
  assert.equal(summarizeWorkflow(run, jobs).gateSeconds, null);
  assert.equal(summarizeWorkflow(run, jobs, { gateName: "Dev Gate" }).gateSeconds, 90);
  const gateless = summarizeWorkflow(run, jobs, { gateName: null });
  assert.equal(gateless.gateSeconds, null);
  assert.equal(gateless.workflowSeconds, 90);
  assert.equal(gateless.gateName, null);
});

const request = { pairId: "pilot-1", mode: "A", scenario: "workflow", cacheCohort: "cold", order: "AB", tool: "",
  sourceSha: "a".repeat(40), baseSha: "c".repeat(40), cacheNamespace: "pilot-1-A" };

test("dispatch input is checked against the trusted policy before source code runs", () => {
  assert.equal(validateDispatch(policy, request), null);
  assert.throws(() => validateDispatch(policy, { ...request, cacheCohort: "warm" }), /verified shared cache/);
  assert.throws(() => validateDispatch(policy, { ...request, sourceSha: "main" }), /source SHA/);
  assert.throws(() => validateDispatch(policy, { ...request, baseSha: "abc" }), /base SHA/);
  assert.throws(() => validateDispatch(policy, { ...request, scenario: "everything" }), /scenario/);
  assert.throws(() => validateDispatch(policy, { ...request, pairId: "a b;rm" }), /pair id/);
  assert.throws(() => validateDispatch(policy, { ...request, tool: "unknown" }), /unknown tool/);
  // A disabled tool cannot be measured in mode B.
  const withDisabled = { ...policy, tools: [...policy.tools, { ...enabled, id: "disabled-fixture", mode: "disabled", approval: null }] };
  assert.throws(() => validateDispatch(withDisabled, { ...request, mode: "B", tool: "disabled-fixture" }), /enables/);
  const enabledPolicy = { ...policy, tools: [{ ...enabled, id: "actionlint" }] };
  assert.equal(validateDispatch(enabledPolicy, { ...request, mode: "B", tool: "actionlint" }).id, "actionlint");
  // A tool measured only from its own workflow is refused in mode B, not left as a missing observation.
  const ownWorkflow = { ...policy, tools: [{ ...enabled, id: "codeql", benchmark: false }] };
  assert.throws(() => validateDispatch(ownWorkflow, { ...request, mode: "B", tool: "codeql" }), /no candidate step/);
  assert.equal(validateDispatch(ownWorkflow, { ...request, mode: "A", tool: "codeql" }).id, "codeql");
  assert.throws(() => validatePolicy({ ...policy, tools: [{ ...enabled, benchmark: "no" }] }), /benchmark must be/);
});

test("every enabled tool has a mode B step in the benchmark workflow or is marked benchmark: false", () => {
  const benchmark = readFileSync(new URL("../.github/workflows/quality-benchmark.yml", import.meta.url), "utf8");
  assert.ok(benchmark.indexOf("Start candidate timer") < benchmark.indexOf("Install candidate (actionlint)"));
  assert.ok(benchmark.indexOf("Run candidate (sbom)") < benchmark.indexOf("BENCH_CANDIDATE_END_MS"));
  assert.ok(benchmark.includes("options: [cold]"));
  for (const tool of policy.tools.filter((entry) => entry.mode !== "disabled")) {
    const hasStep = benchmark.includes(`inputs.mode == 'B' && inputs.tool == '${tool.id}'`);
    assert.ok(hasStep !== (tool.benchmark === false), `${tool.id}: B step ${hasStep}, benchmark ${tool.benchmark}`);
  }
});

test("native release attestation uses the pinned action only in the build job, advisory, on exact verified files", () => {
  const tool = policy.tools.find((entry) => entry.id === "attestation");
  const workflow = readFileSync(new URL(`../${tool.workflow}`, import.meta.url), "utf8");
  assert.equal(tool.mode, "advisory");
  assert.equal(tool.benchmark, false);
  assert.equal(workflow.split(`actions/attest-build-provenance@${tool.pin} # v${tool.version}`).length - 1, 1);
  assert.equal(workflow.split("attestations: write").length - 1, 1);
  const build = workflow.slice(workflow.indexOf("  build-native-assets:"), workflow.indexOf("  publish-release:"));
  assert.ok(build.includes("attestations: write") && build.includes("id-token: write"));
  const step = build.slice(build.indexOf("- name: Attest build provenance"), build.indexOf("- name: Record attestation outcome"));
  // The step timeout matches the policy timeout, so a stuck attestation stops and the release goes on.
  assert.ok(step.includes(`timeout-minutes: ${tool.timeoutSeconds / 60}\n`), "attestation step timeout must match the policy");
  assert.ok(step.includes("continue-on-error: true"));
  assert.ok(step.includes("steps.package.outputs.archive_upload") && step.includes("steps.package.outputs.archive_checksum_upload"));
  // Attest only after the bundle was verified and smoke tested, and before it is uploaded.
  assert.ok(build.indexOf("- name: Smoke test") < build.indexOf("- name: Attest build provenance"));
  assert.ok(build.indexOf("- name: Record attestation outcome") < build.indexOf("- name: Upload release payload"));
});

test("an observation binds the exact source, harness, policy and runner and fails on a failed tool run", () => {
  const environment = { GITHUB_SHA: "d".repeat(40), ImageOS: "ubuntu24", ImageVersion: "1", RUNNER_ARCH: "X64",
    GITHUB_RUN_ID: "9", GITHUB_RUN_ATTEMPT: "1", BENCH_CANDIDATE_START_MS: "100000", BENCH_CANDIDATE_END_MS: "112000" };
  const a = observe(policy, request, { records: [], sourceTree: "b".repeat(40), environment });
  assert.equal(a.outcome, "success");
  assert.equal(a.binding.policyDigest, policyDigest(policy));
  assert.equal(a.binding.harnessRevision, "d".repeat(40));
  assert.equal(a.metrics.seconds, 0);
  assert.equal(validatePairs([a, { ...a, mode: "B", cacheNamespace: "pilot-1-B" }]).length, 1);
  const enabledPolicy = { ...policy, tools: [{ ...enabled, id: "actionlint" }] };
  const digest = policyDigest(enabledPolicy);
  const b = { ...request, mode: "B", tool: "actionlint" };
  const tree = "b".repeat(40);
  const run = (execution, extra = {}) => ({ tool: "actionlint", policyDigest: digest, execution, seconds: 3, ...extra });
  const completed = observe(enabledPolicy, b, { records: [run("completed")], sourceTree: tree, environment });
  assert.deepEqual(completed.metrics, { seconds: 12, scanSeconds: 3, prepareSeconds: 9 });
  assert.equal(completed.measurementVersion, 2);
  assert.equal(completed.evidence.candidateStartMs, 100000);
  assert.deepEqual(observe(enabledPolicy, b, { records: [run("completed", { totalSeconds: 8 })], sourceTree: tree, environment }).metrics, completed.metrics);
  for (const timer of [{}, { ...environment, BENCH_CANDIDATE_END_MS: "99000" }, { ...environment, BENCH_CANDIDATE_END_MS: "101000" }]) {
    const invalid = observe(enabledPolicy, b, { records: [run("completed")], sourceTree: tree, environment: timer });
    assert.equal(invalid.outcome, "failure");
    assert.equal(invalid.metrics.seconds, null);
  }
  assert.throws(() => observe(enabledPolicy, { ...b, cacheCohort: "warm" }, { records: [run("completed")], sourceTree: tree, environment }), /verified shared cache/);
  assert.equal(observe(enabledPolicy, b, { records: [run("timeout")], sourceTree: tree, environment }).outcome, "timeout");
  assert.equal(observe(enabledPolicy, b, { records: [run("cancelled")], sourceTree: tree, environment }).outcome, "cancelled");
  assert.equal(observe(enabledPolicy, b, { records: [run("failed")], sourceTree: tree, environment }).outcome, "failure");
  // Completed without full coverage (for example no ShellCheck): not a comparable success.
  assert.equal(observe(enabledPolicy, b, { records: [run("completed", { coverage: "partial" })], sourceTree: tree, environment }).outcome, "failure");
  // No record of this tool under this policy: missing, not a 0-second success.
  for (const records of [[], [run("completed", { tool: "zizmor" })], [run("completed", { policyDigest: "sha256:old" })]]) {
    const missing = observe(enabledPolicy, b, { records, sourceTree: tree, environment });
    assert.equal(missing.outcome, "missing");
    assert.equal(missing.metrics.seconds, null);
  }
});
