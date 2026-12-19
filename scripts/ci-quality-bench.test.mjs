import assert from "node:assert/strict";
import { test } from "node:test";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { basename, dirname, join } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { PassThrough } from "node:stream";
import { EventEmitter } from "node:events";
import { BENCHMARK_ADMISSION_SCHEMA, BENCHMARK_REPOSITORY, BENCHMARK_WORKFLOW, RUN_SCHEMA, bindExecutionContext,
  classifyExit, comparePairs, compareText, evaluateBudget, fixedSystemGit, markdown, observe, policyDigest, qualityGit, readRecordEvidence, readTrustedInputs, resolveSelection,
  runTool, validateDispatch, validatePairs, validatePolicy } from "./ci-quality-bench.mjs";
import { summarizeWorkflow } from "./ci-performance.mjs";
import { executePhase, runCandidates } from "./ci-quality-benchmark-runner.mjs";
import { collectAdmissionSnapshot, createAdmissionGet, evaluateAdmission } from "./ci-quality-benchmark-admission.mjs";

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

test("every benchmark-enabled tool uses the fixed runner catalog, with admission before source checkout", () => {
  const benchmark = readFileSync(new URL("../.github/workflows/quality-benchmark.yml", import.meta.url), "utf8");
  assert.ok(benchmark.includes("options: [A, B, C]") && benchmark.includes("options: [AB, BA, AC, CA]"));
  assert.ok(benchmark.includes("options: [cold]"));
  const admission = benchmark.indexOf("ci-quality-benchmark-admission.mjs admit");
  const source = benchmark.indexOf("path: source");
  const runner = benchmark.indexOf("ci-quality-benchmark-runner.mjs run");
  assert.ok(admission > 0 && admission < source && source < runner);
  assert.equal(benchmark.match(/if: steps\.admission\.outputs\.admitted == 'true'/g)?.length, 2);
  assert.ok(benchmark.includes("actions: read") && benchmark.includes("timeout-minutes: 45"));
  assert.ok(benchmark.includes("cancel-in-progress: false") && benchmark.includes("group: quality-benchmark"));
  assert.ok(benchmark.includes("--runner-receipt") && benchmark.includes("--admission"));
  assert.ok(!benchmark.includes("BENCH_CANDIDATE_START_MS") && !benchmark.includes("BENCH_CANDIDATE_END_MS"));
  assert.equal(benchmark.match(/GH_TOKEN:/g)?.length, 1);
  const inputs = readTrustedInputs(harnessRoot);
  for (const tool of policy.tools.filter(tool => tool.mode !== "disabled")) {
    const request = fixtureRequest({ mode: "B", order: "AB", candidateSet: "", tool: tool.id });
    if (tool.benchmark === false) assert.throws(() => resolveSelection(policy, request, inputs));
    else assert.equal(resolveSelection(policy, request, inputs).descriptors[0].id, tool.id);
  }
});

test("native release attestation uses the pinned action only in the build job, advisory, on exact verified files", () => {
  const tool = policy.tools.find((entry) => entry.id === "attestation");
  const workflow = readFileSync(new URL(`../${tool.workflow}`, import.meta.url), "utf8");
  assert.equal(tool.mode, "advisory");
  assert.equal(tool.benchmark, false);
  assert.equal(workflow.split(`actions/attest-build-provenance@${tool.pin} # v${tool.version}`).length - 1, 1);
  assert.equal(workflow.split("attestations: write").length - 1, 1);
  const build = workflow.slice(workflow.indexOf("  build-native-assets:"), workflow.indexOf("  select-native-assets:"));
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

test("both publishers stage only native inputs from the selected producer IDs", () => {
  const workflow = readFileSync(new URL("../.github/workflows/release-native-assets.yml", import.meta.url), "utf8");
  const build = workflow.slice(workflow.indexOf("  build-native-assets:"), workflow.indexOf("  select-native-assets:"));
  const select = workflow.slice(workflow.indexOf("  select-native-assets:"), workflow.indexOf("  publish-release:"));
  assert.ok(build.indexOf("- name: Seal native release payload receipt") > build.indexOf("- name: Smoke test"));
  assert.ok(build.includes("native-release-${{ matrix.target }}-attempt-${{ github.run_attempt }}"));
  assert.match(select, /needs: build-native-assets/);
  assert.match(select, /actions: read/);
  assert.doesNotMatch(select, /attestations: write|id-token: write|contents: write|NODE_AUTH_TOKEN/);
  assert.match(select, /jobs\?filter=all/);
  for (const publisher of workflow.slice(workflow.indexOf("  publish-release:")).split("\n  publish-npm:")) {
    assert.ok(publisher.includes("      - select-native-assets"));
    assert.ok(publisher.includes("artifact-ids: ${{ needs.select-native-assets.outputs.ids }}"));
    const stage = publisher.indexOf("node npm/scripts/native-release-payloads.mjs stage native-payloads release-assets");
    assert.ok(stage >= 0 && stage < publisher.indexOf("node npm/scripts/verify-native-release-assets.mjs"));
  }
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

const harnessRoot = fileURLToPath(new URL("..", import.meta.url));
const rawHash = bytes => createHash("sha256").update(bytes).digest("hex");
const clone = value => structuredClone(value);
const fixtureRequest = (overrides = {}) => ({
  measurementVersion: 3, pairId: "v3-pair", mode: "C", order: "AC", scenario: "workflow",
  cacheCohort: "cold", tool: "", candidateSet: "static-candidates-v1",
  sourceSha: "a".repeat(40), baseSha: "c".repeat(40), cacheNamespace: "fixture-C", ...overrides,
});
function contextFor(request, runId = "9", trustedInputs = readTrustedInputs(harnessRoot), fixturePolicy = policy) {
  const selection = resolveSelection(fixturePolicy, request, trustedInputs);
  return bindExecutionContext(selection, {
    sourceSha: request.sourceSha, sourceTree: "b".repeat(40), baseSha: request.baseSha,
    lockfiles: ["Cargo.lock", "package-lock.json", "desktop/package-lock.json", "npm/package-lock.json"].map(path => ({ path, sha256: null })),
  }, { harnessRevision: "d".repeat(40), policyDigest: policyDigest(fixturePolicy), trustedInputs },
  { runId, attempt: 1, runnerImage: "ubuntu24", runnerImageVersion: "1", platform: "linux", architecture: "x64", nodeVersion: "v22.0.0" });
}
const fixtureEnvironment = context => ({
  GITHUB_REPOSITORY: BENCHMARK_REPOSITORY.name, GITHUB_REPOSITORY_ID: String(BENCHMARK_REPOSITORY.id),
  GITHUB_WORKFLOW_REF: BENCHMARK_REPOSITORY.name + "/" + BENCHMARK_WORKFLOW + "@refs/heads/fixture",
  GITHUB_SHA: context.identity.harnessRevision, GITHUB_RUN_ID: context.identity.runId, GITHUB_RUN_ATTEMPT: String(context.identity.attempt),
  ImageOS: "ubuntu24", ImageVersion: "1", RUNNER_ARCH: "X64", GH_TOKEN: "benchmark-fixture-secret",
  GITHUB_TOKEN: "benchmark-fixture-secret", gIt_DiR: "unexpected-fixture-directory",
});
const fixtureAdmission = (context, request) => ({
  schema: BENCHMARK_ADMISSION_SCHEMA, status: "admitted", reasons: [], snapshotDigest: "sha256:" + "e".repeat(64),
  identity: {
    ...context.identity, repository: BENCHMARK_REPOSITORY.name, repositoryId: BENCHMARK_REPOSITORY.id,
    workflowId: 23, workflowPath: BENCHMARK_WORKFLOW, pairId: request.pairId, mode: request.mode, order: request.order,
  },
});
function scanRow(id, context, extra = {}) {
  const descriptor = context.selection.descriptors.find(descriptor => descriptor.id === id);
  return {
    schema: RUN_SCHEMA, tool: id, version: descriptor.version,
    policyDigest: context.identity.policyDigest, commit: context.identity.sourceSha,
    runId: context.identity.runId, attempt: String(context.identity.attempt), execution: "completed",
    findings: "none", coverage: id === "zizmor" ? "offline" : id === "sbom" ? "source-inventory" : "complete",
    publish: "not-attempted", seconds: 0.25, exitCode: 0,
    ...(id === "gitleaks" ? { phase: "scan" } : {}),
    ...(id === "cargo-deny" ? { toolchain: context.expectedToolchains.rust, database: {
      revision: descriptor.externalInputs.advisoryRevision, expectedRevision: descriptor.externalInputs.advisoryRevision,
      unchanged: true, ageDays: 2, registryIdentity: null,
    } } : {}),
    ...extra,
  };
}

async function runnerFixture(t, { request: requestChanges = {}, runId = "9", phase, shallow = true, postContext, monotonicNow, admission: admissionChange } = {}) {
  const directory = mkdtempSync(join(tmpdir(), "akra-bench-v3-"));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  const request = fixtureRequest(requestChanges);
  request.cacheNamespace = "fixture-" + request.mode + "-" + runId;
  const context = contextFor(request, runId), environment = fixtureEnvironment(context);
  const admission = fixtureAdmission(context, request);
  admissionChange?.(admission);
  const recordsPath = join(directory, "results", "runs.jsonl");
  const calls = [];
  let ticks = 0, shallowReads = 0;
  const append = record => appendFileSync(recordsPath, JSON.stringify(record) + "\n");
  const receipt = await runCandidates({
    policy, request, context, admission, environment, sourceRoot: join(directory, "source"),
    harnessRoot, resultsDirectory: dirname(recordsPath), temporaryRoot: directory,
  }, {
    collectContext: () => postContext ? postContext(context) : context,
    monotonicNow: monotonicNow ?? (() => ++ticks * 1000), utcNow: () => "2026-12-07T10:00:00.000Z",
    readShallow: () => { shallowReads++; return shallow; },
    runPhase: async call => {
      calls.push(call);
      assert.equal(call.env.GH_TOKEN, undefined);
      assert.equal(call.env.GITHUB_TOKEN, undefined);
      assert.equal(call.env.gIt_DiR, undefined);
      assert.notEqual(call.env.AKRA_CI_QUALITY_CARGO_HOME, process.env.CARGO_HOME);
      const id = call.program === "node" ? basename(call.args[0]).replace(/^ci-quality-/, "").replace(/\.mjs$/, "") : null;
      const result = phase?.({ call, id, append, context, request, calls });
      if (result !== undefined) return result;
      if (call.program === "node" && call.args[1] === "scan") append(scanRow(id, context));
      return { exitCode: 0, signal: null };
    },
  });
  const makeObservation = ({ value = receipt, evidence = readRecordEvidence(recordsPath), observedContext = context } = {}) => {
    const bytes = Buffer.from(JSON.stringify(value, null, 2) + "\n");
    writeFileSync(join(directory, "runner.json"), bytes);
    return observe(policy, request, { context: observedContext, selection: context.selection,
      runnerReceipt: value, receiptEvidence: { value: JSON.parse(bytes), file: { path: "runner.json", bytes: bytes.length, sha256: rawHash(bytes) } },
      admission, recordEvidence: evidence, environment });
  };
  return { directory, request, context, environment, admission, receipt, recordsPath, calls, shallowReads, append, makeObservation };
}

const fixedGitFixture = (platform, { metadata: alterMetadata, canonical: alterCanonical } = {}) => {
  const executable = platform === "win32" ? "C:/Program Files/Git/cmd/git.exe" : "/usr/bin/git";
  const inspected = [], canonicalized = [];
  return {
    inspected, canonicalized, executable,
    options: {
      platform,
      inspectPath: path => {
        inspected.push(path);
        const metadata = { uid: 0, mode: 0o755, isFile: () => path === executable,
          isDirectory: () => path !== executable, isSymbolicLink: () => false };
        return alterMetadata?.(path, metadata) ?? metadata;
      },
      canonicalPath: path => {
        canonicalized.push(path);
        return alterCanonical?.(path) ?? (platform === "win32" ? path.replaceAll("/", "\\").toUpperCase() : path);
      },
    },
  };
};

test("canonical ordering preserves the historical UTF-16 policy digest", () => {
  const keys = ["z", "A", "a", "_", "한글", "é", "e\u0301", "😀", "10", "2"];
  assert.deepEqual([...keys].sort(compareText), [...keys].sort());
  const input = Object.fromEntries(keys.map((key, index) => [key, { key, index }]));
  const historical = value => Array.isArray(value) ? "[" + value.map(historical).join(",") + "]"
    : value && typeof value === "object" ? "{" + Object.keys(value).sort().map(key => JSON.stringify(key) + ":" + historical(value[key])).join(",") + "}"
      : JSON.stringify(value);
  for (const value of [input, policy]) {
    assert.equal(policyDigest(value), "sha256:" + createHash("sha256").update(historical(value)).digest("hex"));
  }
});

test("quality Git uses the fixed installation and ignores inherited repository overrides", () => {
  const directory = mkdtempSync(join(tmpdir(), "akra-quality-direct-git-"));
  try {
    const repo = join(directory, "repo"), other = join(directory, "other"), emptyPath = join(directory, "no-git");
    for (const path of [repo, other, emptyPath]) mkdirSync(path);
    qualityGit(repo, ["init", "-q"]);
    qualityGit(other, ["init", "-q"]);
    const expected = qualityGit(repo, ["rev-parse", "--show-toplevel"]).trim();
    const env = { ...process.env, PATH: emptyPath, GIT_DIR: join(other, ".git"), GIT_WORK_TREE: other,
      GIT_CONFIG_COUNT: "1", GIT_CONFIG_KEY_0: "core.bare", GIT_CONFIG_VALUE_0: "true" };
    assert.equal(qualityGit(repo, ["rev-parse", "--show-toplevel"], env).trim(), expected);
    assert.equal(qualityGit(repo, ["rev-parse", "--is-bare-repository"], env).trim(), "false");
  } finally { rmSync(directory, { recursive: true, force: true }); }
});

test("system Git selects only the fixed canonical installation for each supported host", () => {
  for (const platform of ["linux", "darwin", "win32"]) {
    const fixture = fixedGitFixture(platform);
    assert.equal(fixedSystemGit(fixture.options), fixture.executable);
    const expected = platform === "win32"
      ? ["C:/", "C:/Program Files", "C:/Program Files/Git", "C:/Program Files/Git/cmd", fixture.executable]
      : ["/", "/usr", "/usr/bin", fixture.executable];
    assert.deepEqual(fixture.inspected, expected);
    assert.deepEqual(fixture.canonicalized, expected);
  }
});

test("system Git rejects writable, redirected, missing and unsupported installations without reflecting details", () => {
  const rejected = fixture => assert.throws(() => fixedSystemGit(fixture.options),
    error => error.message === "system Git is unavailable or untrusted");
  for (const platform of ["linux", "darwin"]) {
    for (const target of ["/", "/usr", "/usr/bin", "/usr/bin/git"]) {
      for (const invalid of [{ uid: 1000 }, { mode: 0o775 }, { mode: 0o757 }]) {
        rejected(fixedGitFixture(platform, { metadata: (path, metadata) => path === target ? { ...metadata, ...invalid } : metadata }));
      }
    }
  }
  for (const platform of ["linux", "win32"]) {
    const fixture = fixedGitFixture(platform);
    const targets = platform === "win32"
      ? ["C:/", "C:/Program Files", "C:/Program Files/Git", "C:/Program Files/Git/cmd", fixture.executable]
      : ["/", "/usr", "/usr/bin", fixture.executable];
    for (const target of targets) {
      rejected(fixedGitFixture(platform, { metadata: (path, metadata) =>
        path === target ? { ...metadata, isSymbolicLink: () => true } : metadata }));
      rejected(fixedGitFixture(platform, { metadata: (path, metadata) =>
        path === target ? { ...metadata, isDirectory: () => false, isFile: () => false } : metadata }));
      rejected(fixedGitFixture(platform, { canonical: path => path === target ? path + "/redirected" : path }));
      rejected(fixedGitFixture(platform, { metadata: (path, metadata) => {
        if (path === target) throw new Error("benchmark-fixture-secret");
        return metadata;
      } }));
    }
  }
  const unsupported = fixedGitFixture("freebsd");
  rejected(unsupported);
  assert.deepEqual(unsupported.inspected, []);
  assert.deepEqual(unsupported.canonicalized, []);
});

test("the runner executes a Git phase with the fixed installation even with an unrelated PATH", async () => {
  const child = new EventEmitter(), signals = new EventEmitter(), calls = [];
  const args = ["-C", "fixture-source", "fetch", "--no-tags", "origin", "a".repeat(40)];
  const environment = { PATH: "fixture-path-without-git" };
  const result = await executePhase({ program: "git", args, cwd: "fixture-root", env: environment, timeoutMs: 1000 }, {
    signalSource: signals,
    spawnCommand: (command, actualArgs, options) => {
      calls.push({ command, args: actualArgs, options });
      queueMicrotask(() => child.emit("close", 0, null));
      return child;
    },
  });
  assert.equal(calls.length, 1);
  assert.equal(calls[0].command, fixedSystemGit());
  assert.deepEqual(calls[0].args, args);
  assert.equal(calls[0].options.shell, false);
  assert.equal(calls[0].options.env, environment);
  assert.equal(result.exitCode, 0);
  assert.equal(result.spawnError, false);
  assert.equal(signals.listenerCount("SIGTERM"), 0);
});

test("trusted toolchain pins are parsed by line without ambiguous whitespace backtracking", t => {
  const directory = mkdtempSync(join(tmpdir(), "akra-bench-toolchain-"));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  const original = readTrustedInputs(harnessRoot);
  for (const { path } of original.files) {
    mkdirSync(dirname(join(directory, path)), { recursive: true });
    writeFileSync(join(directory, path), readFileSync(join(harnessRoot, path)));
  }
  const target = join(directory, "rust-toolchain.toml");
  const padding = " ".repeat(128 * 1024);
  for (const text of [
    '[toolchain]\nchannel = "1.95.0"\n',
    '[toolchain]\r\n\tchannel\t = \t"1.95.0"\t\r\n',
    '[toolchain]\n' + padding + 'channel = "1.95.0"' + padding + '\n',
    '# channel = "9.9.9"\nchannel = "1.95.0"\nchannel = "2.0.0"\n',
  ]) {
    writeFileSync(target, text);
    const inputs = readTrustedInputs(directory);
    assert.equal(inputs.rustToolchain, "1.95.0");
    assert.equal(inputs.files.find(file => file.path === "rust-toolchain.toml").sha256, rawHash(Buffer.from(text)));
    assert.deepEqual(inputs.files.map(file => file.path), original.files.map(file => file.path));
  }
  for (const text of [
    'channel = "stable"\n', 'channel = "1.95"\n', 'channel = "1.95.0-beta"\n',
    'xchannel = "1.95.0"\n', 'channel = "1.95.0" trailing\n',
    'channel\n=\n"1.95.0"\n', padding + 'channel = "1.95.0x"' + padding + '\n',
    ' \t\n'.repeat(16 * 1024) + 'channel = "1.95.0x"\n',
  ]) {
    writeFileSync(target, text);
    assert.throws(() => readTrustedInputs(directory), /^Error: trusted Rust toolchain is not pinned$/);
  }
});

test("trusted candidate sets bind order, wrappers, configuration, pins and execution facts", () => {
  const request = fixtureRequest(), inputs = readTrustedInputs(harnessRoot);
  const selected = resolveSelection(policy, request, inputs);
  assert.deepEqual(selected.orderedCandidates, ["actionlint", "gitleaks", "jscpd", "zizmor"]);
  for (const id of ["actionlint", "cargo-deny", "gitleaks", "jscpd", "sbom", "zizmor"]) {
    const single = resolveSelection(policy, fixtureRequest({ mode: "B", order: "AB", tool: id, candidateSet: "" }), inputs);
    assert.equal(single.descriptors[0].id, id);
    assert.ok(single.descriptors[0].phases.some(phase => phase.phase === "scan"));
  }
  for (const change of [
    { tool: "actionlint" }, { mode: "C", order: "AB" }, { candidateSet: "unknown-set" },
    { mode: "B", order: "AB", tool: "codeql", candidateSet: "" }, { pairId: "p\n" },
  ]) assert.throws(() => resolveSelection(policy, { ...request, ...change }, inputs));
  const alteredPolicy = clone(policy);
  alteredPolicy.experiment.candidateSets["static-candidates-v1"].reverse();
  assert.notEqual(resolveSelection(alteredPolicy, request, inputs).candidateSetDigest, selected.candidateSetDigest);
  const alteredInputs = clone(inputs);
  alteredInputs.files.find(file => file.path.endsWith("ci-quality-actionlint.mjs")).sha256 = "0".repeat(64);
  assert.notEqual(resolveSelection(policy, request, alteredInputs).candidateSetDigest, selected.candidateSetDigest);
  const context = contextFor(request);
  assert.notEqual(contextFor(request, "10", alteredInputs).executionContextDigest, context.executionContextDigest);
  assert.equal(contextFor(request, "10").executionContextDigest, context.executionContextDigest, "run identity is not a comparison input");
});

test("A performs no phases and B/C share real wrapper argv, raw spans and one wall bracket", async t => {
  const a = await runnerFixture(t, { request: { mode: "A" } });
  assert.equal(a.calls.length, 0); assert.equal(a.shallowReads, 0);
  assert.equal(a.receipt.bracket.seconds, 0);
  assert.equal(a.makeObservation().comparisonEligible, true);
  assert.ok(a.makeObservation().externalInputs.every(input => input.actual.state === "not-applicable"));
  const c = await runnerFixture(t);
  assert.equal(c.receipt.outcome, "success");
  assert.equal(c.calls.length, 10);
  assert.equal(c.receipt.phases.length, 10);
  const observation = c.makeObservation();
  assert.equal(observation.outcome, "success");
  assert.equal(observation.comparisonEligible, true, JSON.stringify(observation.comparisonReasons));
  assert.equal(observation.metrics.scanSeconds, 1);
  assert.equal(observation.metrics.seconds, c.receipt.bracket.seconds);
  assert.equal(observation.metrics.prepareSeconds, c.receipt.bracket.seconds - 1);
  assert.equal(readRecordEvidence(c.recordsPath).lines.length, 4);
  const b = await runnerFixture(t, { request: { mode: "B", order: "AB", candidateSet: "", tool: "actionlint" } });
  assert.deepEqual(b.calls.map(call => [call.program, call.args[1]]), c.calls.slice(0, 2).map(call => [call.program, call.args[1]]));
  assert.equal(b.makeObservation().comparisonEligible, true);
});

test("mode C cargo uses the fixed advisory argv but unknown registry excludes comparison without losing wall time", async t => {
  const fixture = await runnerFixture(t, { request: { candidateSet: "fast-candidates-v1" } });
  const cargo = fixture.calls.find(call => call.program === "node" && call.args[0].endsWith("ci-quality-cargo-deny.mjs") && call.args[1] === "scan");
  assert.deepEqual(cargo.args.slice(-2), ["--database-revision", policy.experiment.cargoDenySnapshot.advisoryRevision]);
  const observation = fixture.makeObservation();
  assert.equal(observation.outcome, "success");
  assert.equal(observation.comparisonEligible, false);
  assert.deepEqual(observation.comparisonReasons, ["registry-snapshot-unknown"]);
  assert.equal(observation.externalInputs.find(input => input.candidate === "cargo-deny").actual.state, "observed");
  assert.equal(observation.externalInputs.find(input => input.candidate === "cargo-deny").actual.registryState, "unknown");
  assert.ok(observation.metrics.seconds > 0);
  const baseline = await runnerFixture(t, { request: { mode: "A", candidateSet: "fast-candidates-v1" }, runId: "10" });
  assert.deepEqual(baseline.makeObservation().comparisonReasons, ["registry-snapshot-unknown"]);
  assert.deepEqual(baseline.makeObservation().externalInputs.find(input => input.candidate === "cargo-deny").actual, { state: "not-run" });
  const [group] = comparePairs([baseline.makeObservation(), observation], { modes: ["A", "C"] }).groups;
  assert.equal(group.pairs, 1); assert.equal(group.completePairs, 0);
  assert.equal(group.outcomes.success, 2);
  assert.equal(group.metrics.seconds.delta.samples, 0);
});

test("a gitleaks installation/exception failure retains raw rows, prevents later phases and is not a scan success", async t => {
  for (const failurePhase of ["install", "exceptions"]) {
    const fixture = await runnerFixture(t, { phase: ({ call, id, append, context }) => {
      if (id === "gitleaks" && call.args[1] === (failurePhase === "install" ? "install" : "scan")) {
        append({ tool: id, phase: failurePhase, execution: "failed", findings: "unknown", coverage: "unknown",
          publish: "not-attempted", seconds: 0, policyDigest: context.identity.policyDigest,
          runId: context.identity.runId, attempt: String(context.identity.attempt), error: "benchmark-fixture-secret" });
        return { exitCode: 1, signal: null };
      }
    } });
    const failure = fixture.receipt.phases.find(phase => phase.outcome === "failed");
    assert.equal(failure.candidate, "gitleaks");
    assert.ok(failure.recordSpan.endByte > failure.recordSpan.startByte);
    assert.ok(fixture.receipt.phases.slice(fixture.receipt.phases.indexOf(failure) + 1).every(phase => phase.outcome === "not-started"));
    const observation = fixture.makeObservation();
    assert.equal(observation.outcome, "failure"); assert.equal(observation.comparisonEligible, false);
    assert.equal(observation.metrics.scanSeconds, null); assert.ok(observation.metrics.seconds > 0);
    assert.ok(observation.runs.some(row => row.phase === failurePhase && row.execution === "failed"));
    assert.ok(!JSON.stringify(observation).includes("benchmark-fixture-secret"));
    assert.ok(readFileSync(fixture.recordsPath, "utf8").includes("benchmark-fixture-secret"), "the original artifact is not rewritten");
  }
});

test("history already complete is an explicit skip, while source drift preserves executed spans and excludes comparison", async t => {
  const complete = await runnerFixture(t, { shallow: false });
  const skip = complete.receipt.phases.find(phase => phase.outcome === "skipped");
  assert.equal(skip.reason, "history-already-complete");
  assert.equal(skip.phase, "history"); assert.equal(skip.exitCode, null);
  assert.equal(complete.makeObservation().comparisonEligible, true);
  for (const postContext of [context => ({ ...context, executionContextDigest: "sha256:" + "f".repeat(64) }), () => { throw Error("fixture secret"); }]) {
    const changed = await runnerFixture(t, { postContext });
    assert.equal(changed.receipt.sourceUnchanged, false);
    assert.equal(changed.receipt.outcome, "failure");
    assert.ok(changed.receipt.phases.some(phase => phase.recordSpan.endByte > phase.recordSpan.startByte));
    const observation = changed.makeObservation();
    assert.ok(observation.metrics.seconds > 0);
    assert.equal(observation.comparisonEligible, false);
    assert.ok(observation.comparisonReasons.includes("source-context-changed"));
  }
});

test("a scanner row with wrong provenance fails after execution and retains its raw span", async t => {
  const fixture = await runnerFixture(t, { phase: ({ call, id, append, context }) => {
    if (id === "actionlint" && call.args[1] === "scan") {
      append(scanRow(id, context, { commit: "f".repeat(40) }));
      return { exitCode: 0, signal: null };
    }
  } });
  assert.equal(fixture.receipt.outcome, "failure");
  assert.ok(fixture.receipt.phases[1].recordSpan.endByte > 0);
  assert.ok(fixture.receipt.phases.slice(2).every(phase => phase.outcome === "not-started"));
  assert.equal(readRecordEvidence(fixture.recordsPath).lines.length, 1);
  assert.equal(fixture.makeObservation().comparisonEligible, false);
});


const interruptingScanner = (execution, target = "actionlint") => ({ call, id, append, context }) => {
  if (call.program === "node" && id === target && call.args[1] === "scan") {
    append(scanRow(id, context, { execution, findings: "unknown", coverage: "unknown", exitCode: null,
      error: "benchmark-fixture-secret" }));
    return { exitCode: 1, signal: null, spawnError: false, timedOut: false, cancelled: false };
  }
};

test("scanner interruption survives raw append, runner, observer and A/B or A/C outcome accounting", async t => {
  for (const mode of ["B", "C"]) {
    for (const execution of ["timeout", "cancelled"]) {
      const request = mode === "B" ? { mode, order: "AB", candidateSet: "", tool: "actionlint" } : { mode };
      const fixture = await runnerFixture(t, { request, phase: interruptingScanner(execution, mode === "C" ? "gitleaks" : "actionlint") });
      const stopped = fixture.receipt.phases.find(phase => phase.reason === "scanner-" + execution);
      assert.ok(stopped); assert.equal(stopped.phase, "scan"); assert.equal(stopped.exitCode, 1);
      assert.equal(stopped.outcome, execution); assert.equal(fixture.receipt.outcome, execution);
      assert.ok(fixture.receipt.reasons.includes(stopped.reason));
      assert.ok(stopped.recordSpan.endByte > stopped.recordSpan.startByte);
      assert.ok(fixture.receipt.phases.slice(fixture.receipt.phases.indexOf(stopped) + 1)
        .every(phase => phase.outcome === "not-started"));
      const original = readFileSync(fixture.recordsPath);
      const observation = fixture.makeObservation();
      assert.equal(observation.outcome, execution); assert.equal(observation.comparisonEligible, false);
      assert.equal(observation.metrics.seconds, fixture.receipt.bracket.seconds);
      assert.ok(observation.metrics.seconds > 0); assert.equal(observation.metrics.scanSeconds, null);
      assert.equal(observation.runs.filter(row => row.execution === execution).length, 1);
      assert.ok(!JSON.stringify(observation).includes("benchmark-fixture-secret"));
      assert.deepEqual(readFileSync(fixture.recordsPath), original);
      const baseline = await runnerFixture(t, { request: { ...request, mode: "A" }, runId: "10" });
      const [group] = comparePairs([baseline.makeObservation(), observation], { modes: ["A", mode] }).groups;
      assert.equal(group.pairs, 1); assert.equal(group.completePairs, 0);
      assert.equal(group.outcomes.success, 1); assert.equal(group.outcomes[execution], 1);
      assert.equal(group.outcomes.failure, 0); assert.equal(group.metrics.seconds.delta.samples, 0);
    }
  }
});

test("invalid terminal identity, schema, timing or record count keeps a wrapper failure", async t => {
  const changes = [
    { schema: undefined }, { schema: "unknown-schema" }, { tool: "gitleaks" }, { version: "other-version" },
    { policyDigest: "sha256:" + "f".repeat(64) }, { commit: "f".repeat(40) }, { runId: "90" },
    { attempt: "2" }, { attempt: { value: "1" } }, { phase: "install" }, { execution: "failed" },
    { seconds: undefined }, { seconds: -1 }, { seconds: "0.25" },
  ];
  for (const change of changes) {
    const fixture = await runnerFixture(t, { request: { mode: "B", order: "AB", candidateSet: "", tool: "actionlint" },
      phase: ({ call, id, append, context }) => {
        if (call.args[1] === "scan") {
          append(scanRow(id, context, { execution: "timeout", ...change }));
          return { exitCode: 1, signal: null };
        }
      } });
    assert.equal(fixture.receipt.outcome, "failure", JSON.stringify(change));
    assert.equal(fixture.receipt.phases[1].outcome, "failed");
    assert.equal(fixture.receipt.phases[1].reason, "phase-failed");
    assert.ok(fixture.receipt.phases[1].recordSpan.endByte > 0);
    const original = readFileSync(fixture.recordsPath);
    assert.equal(fixture.makeObservation().outcome, "failure");
    assert.deepEqual(readFileSync(fixture.recordsPath), original);
  }
  for (const kind of ["absent", "duplicate", "malformed"]) {
    const fixture = await runnerFixture(t, { request: { mode: "B", order: "AB", candidateSet: "", tool: "actionlint" },
      phase: ({ call, id, append, context }) => {
        if (call.args[1] !== "scan") return;
        if (kind === "duplicate") {
          append(scanRow(id, context, { execution: "timeout" }));
          append(scanRow(id, context, { execution: "timeout" }));
        } else if (kind === "malformed") {
          appendFileSync(join(call.env.AKRA_CI_QUALITY_RESULTS, "runs.jsonl"), '{"error":"benchmark-fixture-secret"');
        }
        return { exitCode: 1, signal: null };
      } });
    assert.equal(fixture.receipt.outcome, "failure", kind);
    const original = readFileSync(fixture.recordsPath);
    assert.equal(fixture.makeObservation().outcome, "failure");
    assert.deepEqual(readFileSync(fixture.recordsPath), original);
  }
});

test("preparatory failures and abnormal wrapper exits cannot become scanner interruptions", async t => {
  for (const execution of ["timeout", "cancelled"]) {
    for (const phase of ["install", "exceptions", "self-test", "history"]) {
      const fixture = await runnerFixture(t, { phase: ({ call, id, append, context }) => {
        const matches = phase === "history" ? call.program === "git"
          : id === "gitleaks" && call.args[1] === (phase === "install" ? "install" : "scan");
        if (matches) {
          append(scanRow("gitleaks", context, { execution, phase: phase === "history" ? "scan" : phase }));
          return { exitCode: 1, signal: null };
        }
      } });
      assert.equal(fixture.receipt.outcome, "failure", phase);
      assert.ok(!fixture.receipt.phases.some(row => row.reason?.startsWith("scanner-")));
      const observation = fixture.makeObservation();
      assert.equal(observation.outcome, "failure"); assert.ok(observation.runs.some(row => row.execution === execution));
    }
  }
  for (const result of [
    { exitCode: 0, signal: null }, { exitCode: 2, signal: null }, { exitCode: null, signal: null },
    { exitCode: 1, signal: "SIGTERM" }, { exitCode: 1 }, { exitCode: 1, signal: null, spawnError: true },
  ]) {
    const fixture = await runnerFixture(t, { request: { mode: "B", order: "AB", candidateSet: "", tool: "actionlint" },
      phase: args => interruptingScanner("timeout")(args) && result });
    assert.equal(fixture.receipt.outcome, "failure", JSON.stringify(result));
    assert.ok(!fixture.receipt.phases.some(phase => phase.reason?.startsWith("scanner-")));
    assert.equal(fixture.makeObservation().outcome, "failure");
  }
});

test("scanner markers require phase, receipt and trusted evidence agreement even when markers are removed", async t => {
  const fixture = await runnerFixture(t, { request: { mode: "B", order: "AB", candidateSet: "", tool: "actionlint" },
    phase: interruptingScanner("timeout") });
  for (const alter of [
    value => { delete value.phases[1].reason; },
    value => { delete value.phases[1].reason; value.reasons = []; },
    value => { value.reasons = []; },
    value => { value.phases[1].reason = "scanner-cancelled"; },
    value => { value.phases[1].outcome = "cancelled"; },
    value => { value.phases[1].exitCode = 0; },
    value => { value.phases[1].phase = "install"; },
    value => { value.outcome = "cancelled"; },
    value => { value.sourceUnchanged = false; },
    value => { value.identity.sourceSha = "f".repeat(40); },
    value => { value.phases[1].recordSpan.endByte--; },
    value => { value.recordsFile.sha256 = "f".repeat(64); },
    value => { value.bracket.seconds = null; },
    value => { value.phases = []; },
  ]) {
    const value = clone(fixture.receipt); alter(value);
    assert.equal(fixture.makeObservation({ value }).outcome, "failure");
  }
  const missingReasons = clone(fixture.receipt);
  delete missingReasons.phases[1].reason; missingReasons.reasons = [];
  const brokenEvidence = { ...readRecordEvidence(fixture.recordsPath), issues: ["record-evidence-invalid"] };
  const missing = fixture.makeObservation({ value: missingReasons, evidence: brokenEvidence });
  assert.equal(missing.outcome, "failure");
  assert.ok(missing.comparisonReasons.includes("interruption-reason-invalid"), "reason validation precedes raw validation");
  assert.equal(fixture.makeObservation({ observedContext: null }).outcome, "failure");
  const originalAttempt = fixture.admission.identity.attempt;
  fixture.admission.identity.attempt = 2;
  assert.equal(fixture.makeObservation().outcome, "failure");
  fixture.admission.identity.attempt = originalAttempt;
  const noReceiptProof = observe(policy, fixture.request, { context: fixture.context, selection: fixture.context.selection,
    runnerReceipt: fixture.receipt, receiptEvidence: null, admission: fixture.admission,
    recordEvidence: readRecordEvidence(fixture.recordsPath), environment: fixture.environment });
  assert.equal(noReceiptProof.outcome, "failure");
  const alreadyFailed = clone(fixture.receipt); alreadyFailed.outcome = "failure";
  assert.equal(fixture.makeObservation({ value: alreadyFailed }).outcome, "failure", "raw timeout must not undo a later failure");

  const originalRow = readRecordEvidence(fixture.recordsPath).lines[0].record;
  for (const rows of [
    [{ ...originalRow, schema: undefined }], [{ ...originalRow, execution: "cancelled" }],
    [{ ...originalRow, phase: "install" }], [{ ...originalRow, seconds: -1 }],
    [{ ...originalRow, commit: "f".repeat(40) }], [], [originalRow, originalRow],
  ]) {
    writeFileSync(fixture.recordsPath, rows.map(row => JSON.stringify(row) + "\n").join(""));
    const evidence = readRecordEvidence(fixture.recordsPath), value = clone(fixture.receipt);
    value.recordsFile = evidence.file;
    value.phases[1].recordSpan = { startByte: 0, endByte: evidence.file.bytes,
      startLine: rows.length ? 1 : null, endLine: rows.length || null };
    const original = readFileSync(fixture.recordsPath);
    assert.equal(fixture.makeObservation({ value, evidence }).outcome, "failure",
      "a matching file hash cannot replace terminal identity and schema validation");
    assert.deepEqual(readFileSync(fixture.recordsPath), original);
  }
});

test("source, final raw or timer failure after a scanner interruption retains failure and original evidence", async t => {
  for (const failure of ["source", "raw", "timer"]) {
    let recordsPath, invalidClock = false, ticks = 0;
    const fixture = await runnerFixture(t, {
      request: { mode: "B", order: "AB", candidateSet: "", tool: "actionlint" },
      monotonicNow: () => invalidClock ? NaN : ++ticks * 1000,
      phase: args => {
        const result = interruptingScanner("timeout")(args);
        if (result) {
          recordsPath = join(args.call.env.AKRA_CI_QUALITY_RESULTS, "runs.jsonl");
          invalidClock = failure === "timer";
        }
        return result;
      },
      postContext: context => {
        if (failure === "source") return { ...context, executionContextDigest: "sha256:" + "f".repeat(64) };
        if (failure === "raw") appendFileSync(recordsPath, JSON.stringify(scanRow("actionlint", context)) + "\n");
        return context;
      },
    });
    assert.equal(fixture.receipt.outcome, "failure", failure);
    assert.equal(readRecordEvidence(fixture.recordsPath).lines[0].record.execution, "timeout");
    assert.ok(fixture.receipt.phases[1].recordSpan.endByte > 0);
    assert.equal(fixture.makeObservation().outcome, "failure");
    if (failure === "timer") assert.equal(fixture.receipt.phases[1].reason, "timer-invalid");
    else assert.ok(fixture.receipt.bracket.seconds > 0);
  }
});

test("outer timer and cancellation without terminal raw preserve their existing outcome and eligibility separation", async t => {
  for (const outcome of ["timeout", "cancelled"]) {
    const fixture = await runnerFixture(t, { request: { mode: "B", order: "AB", candidateSet: "", tool: "actionlint" },
      phase: ({ call }) => call.args[1] === "scan"
        ? { exitCode: null, signal: "SIGTERM", timedOut: outcome === "timeout", cancelled: outcome === "cancelled" }
        : undefined });
    assert.equal(fixture.receipt.outcome, outcome);
    assert.equal(fixture.receipt.phases[1].reason, "phase-" + outcome);
    assert.equal(readRecordEvidence(fixture.recordsPath).lines.length, 0);
    assert.equal(fixture.makeObservation().outcome, outcome);
    const sourceChanged = clone(fixture.receipt); sourceChanged.sourceUnchanged = false;
    const separated = fixture.makeObservation({ value: sourceChanged });
    assert.equal(separated.outcome, outcome); assert.equal(separated.comparisonEligible, false);
    const brokenEvidence = { ...readRecordEvidence(fixture.recordsPath), issues: ["record-evidence-invalid"] };
    assert.equal(fixture.makeObservation({ evidence: brokenEvidence }).outcome, outcome);
    if (outcome === "timeout") {
      const deadline = clone(fixture.receipt); deadline.phases[1].reason = "candidate-deadline-exceeded";
      assert.equal(fixture.makeObservation({ value: deadline }).outcome, outcome);
    }
    const missing = clone(fixture.receipt); delete missing.phases[1].reason;
    assert.equal(fixture.makeObservation({ value: missing }).outcome, "failure");
  }
});

test("blocked or mismatched admission does not call candidate phases", async t => {
  for (const admission of [value => { value.status = "blocked"; }, value => { value.identity.attempt = 2; }]) {
    const fixture = await runnerFixture(t, { admission });
    assert.equal(fixture.calls.length, 0);
    assert.notEqual(fixture.receipt.outcome, "success");
    assert.equal(fixture.makeObservation().comparisonEligible, false);
  }
});

test("raw evidence changes, duplicate terminal scans, missing receipt and malformed bytes cannot become comparable", async t => {
  const fixture = await runnerFixture(t);
  const original = readFileSync(fixture.recordsPath);
  fixture.append(scanRow("actionlint", fixture.context));
  assert.ok(fixture.makeObservation().comparisonReasons.includes("record-evidence-changed"));
  writeFileSync(fixture.recordsPath, original);
  const modified = clone(fixture.receipt);
  modified.phases[1].recordSpan.endByte -= 1;
  assert.ok(fixture.makeObservation({ value: modified }).comparisonReasons.includes("phase-record-span-invalid"));
  const duplicate = await runnerFixture(t, { phase: ({ call, id, append, context }) => {
    if (id === "actionlint" && call.args[1] === "scan") {
      append(scanRow(id, context)); append(scanRow(id, context)); return { exitCode: 0, signal: null };
    }
  } });
  assert.equal(duplicate.receipt.outcome, "failure");
  assert.equal(duplicate.makeObservation().comparisonEligible, false);
  for (const bad of [Buffer.from('{"error":"benchmark-fixture-secret"'), Buffer.from([0xff, 10])]) {
    writeFileSync(fixture.recordsPath, bad);
    const evidence = readRecordEvidence(fixture.recordsPath);
    assert.deepEqual(evidence.issues, ["record-evidence-invalid"]);
    assert.ok(!JSON.stringify(evidence).includes("benchmark-fixture-secret"));
    assert.equal(fixture.makeObservation({ evidence }).comparisonEligible, false);
  }
  const missing = observe(policy, fixture.request, { context: fixture.context, selection: fixture.context.selection,
    runnerReceipt: null, admission: fixture.admission, environment: fixture.environment, recordEvidence: readRecordEvidence(fixture.recordsPath) });
  assert.equal(missing.outcome, "missing"); assert.equal(missing.metrics.seconds, null);
});

test("partial scanner coverage preserves execution success and wall but is ineligible", async t => {
  const fixture = await runnerFixture(t, { phase: ({ call, id, append, context }) => {
    if (id === "actionlint" && call.args[1] === "scan") {
      append(scanRow(id, context, { coverage: "partial" })); return { exitCode: 0, signal: null };
    }
  } });
  const observation = fixture.makeObservation();
  assert.equal(observation.outcome, "success"); assert.equal(observation.comparisonEligible, false);
  assert.deepEqual(observation.comparisonReasons, ["coverage-incomplete"]);
  assert.ok(observation.metrics.seconds > 0);
});

test("v3 compares actual A/C or C/A sides and excludes wrong modes, retries and mixed v2", async t => {
  for (const order of ["AC", "CA"]) {
    const a = await runnerFixture(t, { request: { mode: "A", order }, runId: "10" });
    const c = await runnerFixture(t, { request: { order }, runId: "11" });
    const observations = [a.makeObservation(), c.makeObservation()];
    const [group] = comparePairs(observations, { modes: ["A", "C"], minimumPairs: 1 }).groups;
    assert.equal(group.completePairs, 1); assert.equal(group.order[order], 1);
    assert.deepEqual(group.metrics.seconds.delta.raw, [c.receipt.bracket.seconds]);
    assert.throws(() => comparePairs([observations[1], observations[0]]), /selected modes/);
    assert.throws(() => comparePairs([...observations, observations[1]], { modes: ["A", "C"] }), /exactly two/);
    const changed = clone(observations[1]); changed.binding.sourceTree = "f".repeat(40);
    assert.throws(() => comparePairs([observations[0], changed], { modes: ["A", "C"] }), /sourceTree/);
    const sameAttempt = clone(observations[1]); sameAttempt.evidence.runId = observations[0].evidence.runId;
    assert.throws(() => comparePairs([observations[0], sameAttempt], { modes: ["A", "C"] }), /one workflow attempt/);
    const missing = comparePairs([observations[0]], { modes: ["A", "C"] }).groups[0];
    assert.equal(missing.pairs, 1); assert.equal(missing.outcomes.missing, 1); assert.equal(missing.completePairs, 0);
  }
  assert.throws(() => comparePairs(pair("old", 1, 2).map(side => ({ ...side, mode: side.mode === "B" ? "C" : "A", order: "AC" })),
    { modes: ["A", "C"] }), /historical A\/B/);
});

const admissionNow = "2026-12-07T12:00:00.000Z";
function historyAttempt({ runId = "90", attempt = 1, minutes = 1, start = "2026-12-07T10:00:00.000Z", conclusion = "success", jobsEmpty = false } = {}) {
  const end = new Date(Date.parse(start) + minutes * 60_000).toISOString();
  const headSha = "a".repeat(40);
  return { runId, attempt, headSha, status: "completed", conclusion,
    createdAt: "2026-11-01T00:00:00.000Z", startedAt: start, updatedAt: end, jobsComplete: true,
    jobs: jobsEmpty ? [] : [{ id: Number(runId) * 10 + attempt, runId, attempt, headSha, status: "completed", conclusion,
      startedAt: start, completedAt: end }] };
}
function admissionSnapshot(history = []) {
  const current = historyAttempt({ runId: "900", minutes: 0 });
  current.headSha = "d".repeat(40); current.status = "in_progress"; current.conclusion = null;
  current.jobs[0] = { ...current.jobs[0], headSha: current.headSha, status: "in_progress", conclusion: null, completedAt: null };
  return {
    schema: "akra.ci-quality.admission-snapshot/1", complete: true,
    repository: BENCHMARK_REPOSITORY, workflow: { id: 23, path: BENCHMARK_WORKFLOW },
    current: { runId: "900", attempt: 1, harnessRevision: current.headSha }, attempts: [...history, current],
  };
}

test("admission reserves the current 45 minutes exactly once and counts failed/retried attempts across a rolling day", () => {
  let result = evaluateAdmission(admissionSnapshot([historyAttempt({ minutes: 75, conclusion: "failure" })]), { now: admissionNow });
  assert.equal(result.status, "admitted");
  assert.deepEqual(result.usage, { observedAttempts: 1, currentAttemptReservations: 1, totalAttempts: 2,
    chargedMinutes: 75, reservedMinutes: 45, totalMinutes: 120 });
  result = evaluateAdmission(admissionSnapshot([historyAttempt({ minutes: 75.01 })]), { now: admissionNow });
  assert.deepEqual(result.reasons, ["runner-minute-cap-exceeded"]);
  const nineteen = Array.from({ length: 19 }, (_, index) => historyAttempt({ runId: String(index + 1), minutes: 0.1 }));
  assert.equal(evaluateAdmission(admissionSnapshot(nineteen), { now: admissionNow }).status, "admitted");
  assert.equal(evaluateAdmission(admissionSnapshot([...nineteen, historyAttempt({ runId: "20" })]), { now: admissionNow }).status, "blocked");
  const bothCaps = evaluateAdmission(admissionSnapshot([...nineteen, historyAttempt({ runId: "20", minutes: 80 })]), { now: admissionNow });
  assert.deepEqual(bothCaps.reasons, ["run-cap-exceeded", "runner-minute-cap-exceeded"]);
  const retry = historyAttempt({ runId: "81", attempt: 2, minutes: 2 });
  const old = historyAttempt({ runId: "81", minutes: 3, start: "2026-11-01T10:00:00.000Z" });
  result = evaluateAdmission(admissionSnapshot([old, retry]), { now: admissionNow });
  assert.equal(result.usage.observedAttempts, 1); assert.equal(result.usage.chargedMinutes, 2);
  const across = historyAttempt({ minutes: 2, start: "2026-12-06T11:59:00.000Z" });
  assert.equal(evaluateAdmission(admissionSnapshot([across]), { now: admissionNow }).usage.chargedMinutes, 2);
});

test("complete denied/startup/empty attempts count in the denominator while ambiguous empty successes block", () => {
  for (const conclusion of ["cancelled", "skipped", "action_required", "startup_failure"]) {
    const snapshot = admissionSnapshot([historyAttempt({ conclusion, jobsEmpty: true })]);
    const result = evaluateAdmission(snapshot, { now: admissionNow });
    assert.equal(result.status, "admitted"); assert.equal(result.usage.observedAttempts, 1); assert.equal(result.usage.chargedMinutes, 0);
  }
  for (const conclusion of ["success", "failure"]) {
    assert.throws(() => evaluateAdmission(admissionSnapshot([historyAttempt({ conclusion, jobsEmpty: true })]), { now: admissionNow }), /history-incomplete/);
  }
  const noJobsProof = admissionSnapshot([historyAttempt()]); delete noJobsProof.attempts[0].jobsComplete;
  assert.throws(() => evaluateAdmission(noJobsProof, { now: admissionNow }), /identity-mismatch/);
});

test("admission rejects active siblings, reversed/future times, duplicate and incomplete histories", () => {
  const active = historyAttempt(); active.status = "queued"; active.conclusion = null; active.jobs = [];
  assert.ok(evaluateAdmission(admissionSnapshot([active]), { now: admissionNow }).reasons.includes("other-attempt-active"));
  for (const mutate of [
    snapshot => { snapshot.complete = false; },
    snapshot => { snapshot.attempts.unshift(clone(snapshot.attempts[0])); },
    snapshot => { snapshot.attempts[0].jobs[0].completedAt = "2026-12-07T09:00:00.000Z"; },
    snapshot => { snapshot.attempts[0].jobs[0].completedAt = "2026-12-08T09:00:00.000Z"; },
    snapshot => { snapshot.attempts[0].jobs[0].startedAt = "2026-02-30T10:00:00.000Z"; },
    snapshot => { snapshot.attempts.at(-1).jobs.push(clone(snapshot.attempts.at(-1).jobs[0])); },
  ]) {
    const snapshot = admissionSnapshot([historyAttempt()]); mutate(snapshot);
    assert.throws(() => evaluateAdmission(snapshot, { now: admissionNow }));
  }
});

const apiPrefix = "/repos/" + BENCHMARK_REPOSITORY.name;
function rawRun(attempt) {
  return {
    id: Number(attempt.runId), run_attempt: attempt.attempt, head_sha: attempt.headSha,
    workflow_id: 23, repository: { id: BENCHMARK_REPOSITORY.id }, head_repository: { id: BENCHMARK_REPOSITORY.id },
    event: "workflow_dispatch", status: attempt.status, conclusion: attempt.conclusion,
    created_at: attempt.createdAt, run_started_at: attempt.startedAt, updated_at: attempt.updatedAt,
  };
}
function rawJob(job) {
  return { id: job.id, run_id: Number(job.runId), run_attempt: job.attempt, head_sha: job.headSha, status: job.status,
    conclusion: job.conclusion, started_at: job.startedAt, completed_at: job.completedAt };
}
function admissionApi(snapshot, { split = false, mutate } = {}) {
  const calls = [], counts = new Map();
  const readGet = async path => {
    calls.push(path); const occurrence = (counts.get(path) ?? 0) + 1; counts.set(path, occurrence);
    let response;
    if (path === apiPrefix) response = { data: { id: BENCHMARK_REPOSITORY.id, full_name: BENCHMARK_REPOSITORY.name }, link: null };
    else if (path === apiPrefix + "/actions/workflows/quality-benchmark.yml") response = { data: { id: 23, path: BENCHMARK_WORKFLOW, state: "active" }, link: null };
    else if (path.startsWith(apiPrefix + "/actions/workflows/23/runs?")) {
      const latest = new Map();
      for (const attempt of snapshot.attempts) {
        if (!latest.has(attempt.runId) || latest.get(attempt.runId).attempt < attempt.attempt) latest.set(attempt.runId, attempt);
      }
      const all = [...latest.values()].map(rawRun), page = Number(new URL("https://api.github.com" + path).searchParams.get("page"));
      const rows = split ? page === 1 ? all.slice(0, 1) : all.slice(1) : all;
      response = { data: { total_count: all.length, workflow_runs: rows },
        link: split && page === 1 ? '<https://api.github.com' + apiPrefix + '/actions/workflows/23/runs?per_page=100&page=2>; rel="next"' : null };
    } else {
      const match = /\/actions\/runs\/(\d+)\/attempts\/(\d+)(\/jobs\?per_page=100&page=1)?$/.exec(path);
      assert.ok(match, "unexpected GET endpoint");
      const attempt = snapshot.attempts.find(row => row.runId === match[1] && row.attempt === Number(match[2]));
      if (!attempt) throw Object.assign(Error("not-found"), { code: "history-incomplete" });
      response = match[3] ? { data: { total_count: attempt.jobs.length, jobs: attempt.jobs.map(rawJob) }, link: null }
        : { data: rawRun(attempt), link: null };
    }
    return mutate ? mutate(path, response, occurrence) ?? response : response;
  };
  return { readGet, calls };
}
const collectFixture = api => collectAdmissionSnapshot({ readGet: api.readGet,
  currentRunId: "900", currentAttempt: 1, harnessRevision: "d".repeat(40) });

test("admission reads every attempt and every page, accepting only current flowing timestamps as harmless drift", async () => {
  const snapshot = admissionSnapshot([historyAttempt({ runId: "81", start: "2026-11-01T10:00:00.000Z" }),
    historyAttempt({ runId: "81", attempt: 2 })]);
  const api = admissionApi(snapshot, { split: true, mutate: (path, response, occurrence) => {
    if (occurrence > 1 && path.includes("/workflows/23/runs?")) {
      const current = response.data.workflow_runs.find(run => run.id === 900);
      if (current) current.updated_at = "2026-12-07T11:59:59.000Z";
    }
    if (occurrence > 1 && path.endsWith("/runs/900/attempts/1")) response.data.updated_at = "2026-12-07T11:59:59.000Z";
  } });
  const actual = await collectFixture(api);
  assert.equal(actual.attempts.length, 3);
  assert.equal(evaluateAdmission(actual, { now: admissionNow }).status, "admitted");
  assert.ok(api.calls.includes(apiPrefix + "/actions/runs/81/attempts/1/jobs?per_page=100&page=1"));
  assert.ok(api.calls.includes(apiPrefix + "/actions/runs/81/attempts/2/jobs?per_page=100&page=1"));
  assert.equal(api.calls.filter(path => path.endsWith("runs?per_page=100&page=2")).length, 2);
});

test("admission refuses malformed second pages, missing attempts, duplicate IDs and non-self history drift", async () => {
  const source = admissionSnapshot([historyAttempt()]);
  const cases = [
    { split: true, mutate: (path, response) => {
      if (path.endsWith("runs?per_page=100&page=2")) response.data.workflow_runs[0].repository.id = 1;
    } },
    { split: true, mutate: (path, response) => {
      if (path.endsWith("runs?per_page=100&page=2")) response.data.workflow_runs[0].id = 90;
    } },
    { mutate: (path, response, occurrence) => {
      if (occurrence > 1 && path.endsWith("runs?per_page=100&page=1")) response.data.workflow_runs[0].updated_at = "2026-12-07T11:59:00.000Z";
    } },
    { mutate: (path, response) => {
      if (path.endsWith("runs?per_page=100&page=1")) response.data.workflow_runs[0].run_attempt = 2;
    } },
    { mutate: (path, response) => { if (path.endsWith("/jobs?per_page=100&page=1")) response.data.total_count += 1; } },
  ];
  for (const options of cases) await assert.rejects(collectFixture(admissionApi(source, options)));
});

test("GET client bounds bytes, requests and time, restricts routes and never reflects token or API body", async () => {
  const calls = [];
  const get = createAdmissionGet({ token: "benchmark-fixture-secret", fetchImpl: async (url, options) => {
    calls.push({ url, options }); return new Response(JSON.stringify({ id: 1 }), { status: 200 });
  }, limits: { maxRequests: 1 } });
  assert.deepEqual((await get(apiPrefix)).data, { id: 1 });
  assert.equal(calls[0].options.method, "GET"); assert.equal(calls[0].options.redirect, "error");
  assert.equal(calls[0].options.headers.Authorization, "Bearer benchmark-fixture-secret");
  await assert.rejects(get(apiPrefix), /api-request-limit/);
  for (const response of [
    () => new Response('{"token":"benchmark-fixture-secret"}', { status: 403 }),
    () => new Response("benchmark-fixture-secret", { status: 200 }),
    () => new Response('{"large":"benchmark-fixture-secret"}', { status: 200 }),
  ]) {
    const client = createAdmissionGet({ token: "benchmark-fixture-secret", fetchImpl: async () => response(),
      limits: { maxResponseBytes: 16, maxTotalBytes: 16 } });
    await assert.rejects(client(apiPrefix), error => !error.message.includes("benchmark-fixture-secret") && /^api-/.test(error.message));
  }
  const denied = createAdmissionGet({ fetchImpl: () => { throw Error("must not call"); } });
  await assert.rejects(denied("/repos/another/repo"), /api-path-invalid/);
  await assert.rejects(denied(apiPrefix + "/actions/runs/1/rerun"), /api-path-invalid/);
  let time = 0;
  const timed = createAdmissionGet({ monotonicNow: () => time, fetchImpl: () => { throw Error("must not call"); } });
  time = 120001;
  await assert.rejects(timed(apiPrefix), /api-time-limit/);
});

test("admission GET preserves the repository and exact workflow/run/attempt route allowlist", async () => {
  const calls = [];
  const client = createAdmissionGet({ fetchImpl: async (url, options) => {
    calls.push({ url, method: options.method });
    return new Response("{}", { status: 200 });
  } });
  const allowed = [
    "", "?per_page=100&page=1",
    "/actions/workflows/quality-benchmark.yml", "/actions/workflows/23",
    "/actions/workflows/quality-benchmark.yml/runs?per_page=100&page=2",
    "/actions/workflows/23/runs", "/actions/runs/9",
    "/actions/runs/9/attempts/2", "/actions/runs/9/attempts/2/jobs?per_page=100&page=1",
  ];
  for (const suffix of allowed) await client(apiPrefix + suffix);
  assert.deepEqual(calls, allowed.map(suffix => ({ url: "https://api.github.com" + apiPrefix + suffix, method: "GET" })));
  for (const suffix of [
    "-another", "/", "/actions/workflows/other.yml", "/actions/workflows/0",
    "/actions/runs/01", "/actions/runs/9/jobs", "/actions/runs/9/attempts/0",
    "/actions/runs/9/attempts/2/jobs/extra", "/actions/runs/9/rerun",
    "/actions/runs/9?per_page=99&page=1", "/actions/runs/9?per_page=100&page=0",
    "/actions/runs/9?per_page=100&page=1&extra=1", "\n",
  ]) {
    await assert.rejects(client(apiPrefix + suffix), /^Error: api-path-invalid$/);
  }
  assert.equal(calls.length, allowed.length, "rejected routes must not reach fetch");
});

test("comparison CLI and blocked always-observe produce bounded JSON without executing candidates", async t => {
  const a = await runnerFixture(t, { request: { mode: "A" }, runId: "10" }), c = await runnerFixture(t, { runId: "11" });
  const input = join(a.directory, "observations.json"), output = join(a.directory, "comparison.json");
  writeFileSync(input, JSON.stringify([a.makeObservation(), c.makeObservation()]));
  const cli = fileURLToPath(new URL("./ci-quality-bench.mjs", import.meta.url));
  const result = spawnSync(process.execPath, [cli, "compare", input, output, "--modes", "A,C"], { encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(JSON.parse(readFileSync(output, "utf8")).groups[0].completePairs, 1);
  const blocked = clone(a.admission); blocked.status = "blocked"; blocked.snapshotDigest = null; blocked.identity.workflowId = null;
  const admissionPath = join(a.directory, "blocked.json"), observationPath = join(a.directory, "blocked-observation.json");
  writeFileSync(admissionPath, JSON.stringify(blocked));
  const request = a.request;
  const env = { ...process.env, ...a.environment, BENCH_MEASUREMENT_VERSION: "3",
    BENCH_PAIR_ID: request.pairId, BENCH_MODE: request.mode, BENCH_ORDER: request.order, BENCH_SCENARIO: request.scenario,
    BENCH_CACHE_COHORT: request.cacheCohort, BENCH_TOOL: request.tool, BENCH_CANDIDATE_SET: request.candidateSet,
    BENCH_SOURCE_SHA: request.sourceSha, BENCH_BASE_SHA: request.baseSha, BENCH_CACHE_NAMESPACE: request.cacheNamespace };
  const observed = spawnSync(process.execPath, [cli, "observe", join(a.directory, "not-checked-out"), observationPath,
    "--runner-receipt", join(a.directory, "absent-runner.json"), "--admission", admissionPath], { env, encoding: "utf8" });
  assert.equal(observed.status, 0, observed.stderr);
  const row = JSON.parse(readFileSync(observationPath, "utf8"));
  assert.equal(row.outcome, "skipped"); assert.equal(row.comparisonEligible, false);
  assert.deepEqual(row.metrics, { seconds: null, scanSeconds: null, prepareSeconds: null });
  assert.equal(row.binding.sourceTree, null);
});

test("completed scans with missing, negative or nonnumeric timing retain wall but cannot supply a comparable result", async t => {
  for (const seconds of [undefined, -1, "0.25"]) {
    const fixture = await runnerFixture(t, {
      request: { mode: "B", order: "AB", candidateSet: "", tool: "actionlint" },
      phase: ({ call, id, append, context }) => {
        if (call.program === "node" && call.args[1] === "scan") {
          append(scanRow(id, context, { seconds })); return { exitCode: 0, signal: null };
        }
      },
    });
    assert.equal(fixture.receipt.outcome, "success");
    const observation = fixture.makeObservation();
    assert.equal(observation.outcome, "failure");
    assert.equal(observation.comparisonEligible, false);
    assert.ok(observation.comparisonReasons.includes("candidate-timing-invalid"));
    assert.ok(observation.metrics.seconds > 0);
    assert.equal(observation.metrics.scanSeconds, null);
    assert.equal(observation.metrics.prepareSeconds, null);
  }
});

test("sequential phase time cannot exceed the preserved wall bracket beyond rounding tolerance", async t => {
  const fixture = await runnerFixture(t, { request: { mode: "B", order: "AB", candidateSet: "", tool: "actionlint" } });
  const impossible = clone(fixture.receipt);
  impossible.phases[0].seconds = impossible.bracket.seconds + 1;
  const observation = fixture.makeObservation({ value: impossible });
  assert.equal(observation.outcome, "failure"); assert.equal(observation.comparisonEligible, false);
  assert.ok(observation.comparisonReasons.includes("phase-timing-invalid"));
  assert.equal(observation.metrics.seconds, fixture.receipt.bracket.seconds);
  const rounded = clone(fixture.receipt);
  rounded.phases[0].seconds = rounded.bracket.seconds - rounded.phases[1].seconds + 1e-8;
  assert.equal(fixture.makeObservation({ value: rounded }).comparisonEligible, true);
});

test("normal offline and source-inventory records remain explicit scopes rather than full online or artifact coverage", async t => {
  for (const [tool, expectedCoverage] of [["zizmor", "offline"], ["sbom", "source-inventory"]]) {
    const fixture = await runnerFixture(t, { request: { mode: "B", order: "AB", candidateSet: "", tool } });
    const observation = fixture.makeObservation();
    assert.equal(observation.selection.descriptors[0].expectedCoverage, expectedCoverage);
    assert.equal(observation.outcome, "success"); assert.equal(observation.comparisonEligible, true);
    assert.equal(observation.runs[0].coverage, expectedCoverage);
    const wrong = await runnerFixture(t, { request: { mode: "B", order: "AB", candidateSet: "", tool },
      phase: ({ call, id, append, context }) => {
        if (call.program === "node" && call.args[1] === "scan") {
          append(scanRow(id, context, { coverage: "complete" })); return { exitCode: 0, signal: null };
        }
      } });
    assert.equal(wrong.makeObservation().comparisonEligible, false, "a broader unsupported scope is not inferred");
  }
});
