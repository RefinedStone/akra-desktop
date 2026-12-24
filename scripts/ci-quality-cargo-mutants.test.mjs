import assert from "node:assert/strict";
import { test } from "node:test";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { PILOT_PACKAGES, SELF_TEST_SECONDS, exitAgrees, install, limitedCommand, mutantSetDigest, mutantsArgs, packageBudget, parseShard,
  provenance, refuseCargoConfig, scanPackage, summarize, trustedEnvironment, trustedToolchain, weeklyShard } from "./ci-quality-cargo-mutants.mjs";

const policy = JSON.parse(readFileSync(new URL("./ci-quality-policy.json", import.meta.url), "utf8"));
const mutants = policy.tools.find((tool) => tool.id === "cargo-mutants");

const mutant = (summary, line = 3, name = `src/lib.rs:${line}:5: replace f -> bool with true`) => ({
  scenario: { Mutant: { name, package: "p", file: "src/lib.rs", function: { function_name: "f" },
    span: { start: { line, column: 5 } }, replacement: "true", genre: "FnValue" } }, summary });
// Like upstream LabOutcome::add, total_mutants counts finished mutants only.
const report = (outcomes, extra = {}) => {
  const count = (summary) => outcomes.filter((outcome) => outcome.summary === summary).length;
  return { outcomes: [{ scenario: "Baseline", summary: "Success" }, ...outcomes], total_mutants: outcomes.length,
    caught: count("CaughtMutant"), missed: count("MissedMutant"), timeout: count("Timeout"), unviable: count("Unviable"), ...extra };
};
const namesOf = (outcomes) => outcomes.map((outcome) => ({ name: outcome.scenario.Mutant.name }));
const list = (count) => Array.from({ length: count }, (_, index) => ({ name: `src/lib.rs:${index + 1}:5: replace f -> bool with true` }));
// A fake runTool that writes outcomes.json and mutants.json where cargo-mutants would, and returns the given exit record.
const fakeRun = (outcomes, record = {}, discovered = undefined) => async (tool, command, args, options) => {
  const output = args[args.indexOf("--output") + 1];
  if (outcomes) {
    mkdirSync(join(output, "mutants.out"), { recursive: true });
    writeFileSync(join(output, "mutants.out", "outcomes.json"), typeof outcomes === "string" ? outcomes : JSON.stringify(outcomes));
    const names = discovered ?? (typeof outcomes === "string" ? [] : namesOf(outcomes.outcomes.slice(1)));
    writeFileSync(join(output, "mutants.out", "mutants.json"), JSON.stringify(names));
  }
  options.stdout.write("::add-mask::x\nok       Unmutated baseline\n");
  return { tool: tool.id, execution: "completed", findings: "none", coverage: "unverified", publish: "not-attempted",
    exitCode: 0, seconds: 1, timeoutSeconds: tool.timeoutSeconds, args, options, ...record };
};
const scan = (runToolImpl, extra = {}) => scanPackage(policy, "/repo", "/bin/cargo-mutants", { packageName: "akra-verification",
  shard: null, toolchain: "1.95.0", cargoHome: "/tmp/home", runToolImpl, write: () => {}, environment: {}, ...extra });

test("the policy pins cargo-mutants, keeps it advisory and scheduled, and maps its exit codes", () => {
  assert.equal(mutants.mode, "advisory");
  assert.equal(mutants.placement, "scheduled");
  assert.match(mutants.pin, /^sha256:[0-9a-f]{64}$/);
  assert.match(mutants.download, new RegExp(`/v${mutants.version}/cargo-mutants-x86_64-unknown-linux-gnu\\.tar\\.gz$`));
  assert.deepEqual(mutants.exitCodes, { clean: [0], findings: [2, 3] });
  assert.deepEqual(PILOT_PACKAGES, ["akra-issue-core", "akra-verification"]);
});

test("the workflow runs only on dispatch and schedule, read-only, one run at a time", () => {
  const workflow = readFileSync(new URL("../.github/workflows/quality-mutation.yml", import.meta.url), "utf8");
  assert.doesNotMatch(workflow, /^\s*(pull_request|pull_request_target|push):/m);
  assert.match(workflow, /^\s*workflow_dispatch:/m);
  assert.match(workflow, /^\s*schedule:/m);
  assert.match(workflow, /^    timeout-minutes: 30$/m);
  assert.match(workflow, /AKRA_CI_MUTANTS_DEADLINE=.*\+ 27 \* 60/);
  assert.match(workflow, /^permissions:\n\s+contents: read\n/m);
  assert.match(workflow, /cancel-in-progress: false/);
  // Dispatch inputs reach the script through env, never through an inline expression in run.
  assert.doesNotMatch(workflow, /run:.*\$\{\{\s*inputs\./);
});

test("arguments ignore the tree's mutants config, test one package and shard round-robin", () => {
  const args = mutantsArgs({ packageName: "akra-issue-core", shard: "1/4", outputDirectory: "/out" });
  for (const flag of ["--no-config", "--no-shuffle", "--baseline"]) assert.ok(args.includes(flag), flag);
  assert.deepEqual(args.slice(args.indexOf("--package"), args.indexOf("--package") + 2), ["--package", "akra-issue-core"]);
  assert.deepEqual(args.slice(args.indexOf("--shard"), args.indexOf("--shard") + 4), ["--shard", "1/4", "--sharding", "round-robin"]);
  assert.ok(!mutantsArgs({ packageName: "p", shard: null, outputDirectory: "/out" }).includes("--shard"));
});

test("each process of a scan has a memory limit on Linux", () => {
  assert.deepEqual(limitedCommand("tool", ["a"], "win32"), ["tool", ["a"]]);
  const [command, args] = limitedCommand("/bin/sh", ["-c", "ulimit -v"], "linux");
  assert.deepEqual([command, args[0]], ["prlimit", `--as=${8 * 1024 ** 3}`]);
  if (process.platform === "linux") assert.equal(execFileSync(command, args, { encoding: "utf8" }).trim(), String(8 * 1024 * 1024));
});

test("shards count from 0, rotate weekly, and reject bad input", () => {
  assert.equal(parseShard("0/4"), "0/4");
  assert.equal(parseShard("all"), null);
  for (const bad of ["4/4", "1/0", "-1/4", "a/b", "1/4; rm", ""]) assert.throws(() => parseShard(bad), /invalid shard/, bad);
  const week = 7 * 24 * 3600 * 1000;
  assert.deepEqual([0, 1, 2, 3, 4].map((n) => weeklyShard(n * week)), ["0/4", "1/4", "2/4", "3/4", "0/4"]);
});

test("the environment forces the trusted toolchain and a private Cargo home", () => {
  const environment = trustedEnvironment({ PATH: "/bin", RUSTUP_HOME: "/r", CARGO_HOME: "/shared", CARGO_TARGET_DIR: "/t",
    CARGO_BUILD_RUSTFLAGS: "x", RUSTFLAGS: "-C x", RUSTC_WRAPPER: "sccache", RUSTUP_TOOLCHAIN: "nightly", GITHUB_TOKEN: "g",
    GIT_DIR: "/other/.git", GIT_WORK_TREE: "/other", git_config_count: "1", GIT_CONFIG_KEY_0: "core.bare" },
  { toolchain: "1.95.0", cargoHome: "/private" });
  assert.deepEqual(environment, { PATH: "/bin", RUSTUP_HOME: "/r", RUSTUP_TOOLCHAIN: "1.95.0", CARGO_HOME: "/private", CARGO_TERM_COLOR: "never" });
});

test("toolchain comes from an exact channel, and a repository Cargo config is refused", () => {
  const root = mkdtempSync(join(tmpdir(), "akra-mutants-test-"));
  try {
    writeFileSync(join(root, "rust-toolchain.toml"), "[toolchain]\nchannel = \"1.95.0\"\n");
    assert.equal(trustedToolchain(root), "1.95.0");
    writeFileSync(join(root, "rust-toolchain.toml"), "[toolchain]\nchannel = \"stable\"\n");
    assert.throws(() => trustedToolchain(root), /exact channel/);
    refuseCargoConfig(root);
    mkdirSync(join(root, ".cargo"));
    writeFileSync(join(root, ".cargo", "config.toml"), "[build]\n");
    assert.throws(() => refuseCargoConfig(root), /refusing/);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("summary counts each outcome separately and never scores a timeout as caught", () => {
  const outcomes = [mutant("CaughtMutant", 1), mutant("MissedMutant", 7), mutant("Timeout", 2), mutant("Unviable", 4)];
  const summary = summarize(report(outcomes), namesOf(outcomes));
  assert.deepEqual({ ...summary, missedMutants: undefined, mutantSetDigest: undefined }, { baseline: "Success", discovered: 4,
    completed: 4, notRun: 0, caught: 1, missed: 1, timeout: 1, unviable: 1, failure: 0, score: 0.5, missedMutants: undefined, mutantSetDigest: undefined });
  assert.deepEqual(summary.missedMutants[0], { file: "src/lib.rs", line: 7, function: "f", replacement: "true", name: "src/lib.rs:7:5: replace f -> bool with true" });
  assert.equal(summary.mutantSetDigest, mutantSetDigest(outcomes.map((outcome) => outcome.scenario.Mutant.name).reverse()));
  assert.equal(summarize(report([mutant("Timeout")]), namesOf([mutant("Timeout")])).score, null);
});

test("the denominator is the discovered list, not upstream total_mutants", () => {
  const done = [mutant("CaughtMutant", 1), mutant("MissedMutant", 2)];
  const summary = summarize(report(done), list(10));
  assert.deepEqual([summary.discovered, summary.completed, summary.notRun], [10, 2, 8]);
});

test("a malformed report or a list that disagrees with the results is rejected", () => {
  const one = [mutant("MissedMutant")];
  assert.throws(() => summarize({}, []), /no outcomes/);
  assert.throws(() => summarize(report(one), null), /no discovered/);
  assert.throws(() => summarize(report([mutant("Weird")]), namesOf([mutant("Weird")])), /unknown outcome/);
  assert.throws(() => summarize({ outcomes: [{ scenario: "Other", summary: "Success" }] }, []), /neither/);
  assert.throws(() => summarize(report(one, { missed: 3 }), namesOf(one)), /does not match/);
  assert.throws(() => summarize(report(one), [...namesOf(one), ...namesOf(one)]), /twice/);
  assert.throws(() => summarize(report([mutant("MissedMutant"), mutant("CaughtMutant")]), namesOf(one)), /two outcomes/);
  assert.throws(() => summarize(report([mutant("MissedMutant", 8)]), namesOf(one)), /not discovered/);
});

test("exit codes must agree with the report; a timeout wins over missed", () => {
  const counts = (missed, timeout) => ({ missed, timeout });
  assert.ok(exitAgrees(0, counts(0, 0)));
  assert.ok(exitAgrees(2, counts(1, 0)));
  assert.ok(exitAgrees(3, counts(1, 1)));
  assert.ok(exitAgrees(3, counts(0, 1)));
  assert.ok(!exitAgrees(0, counts(1, 0)));
  assert.ok(!exitAgrees(2, counts(0, 0)));
  assert.ok(!exitAgrees(2, counts(1, 1)));
  assert.ok(!exitAgrees(3, counts(1, 0)));
});

test("a full run with missed mutants is complete with findings and warning annotations", async () => {
  const lines = [];
  const record = await scan(fakeRun(report([mutant("CaughtMutant"), mutant("MissedMutant", 9)]), { exitCode: 2, findings: "present" }),
    { write: (line) => lines.push(line) });
  assert.equal(record.execution, "completed");
  assert.equal(record.findings, "present");
  assert.equal(record.coverage, "complete");
  assert.equal(record.options.env.RUSTUP_TOOLCHAIN, "1.95.0");
  assert.equal(record.options.cwd, "/repo");
  assert.ok(lines.some((line) => line.startsWith("::warning file=src/lib.rs,line=9,")));
  assert.ok(lines.every((line) => !line.startsWith("::add-mask")), "tool output must be prefixed");
});

test("a shard or a timeout is partial coverage; a clean full run is complete", async () => {
  const clean = await scan(fakeRun(report([mutant("CaughtMutant")])));
  assert.deepEqual([clean.findings, clean.coverage, clean.scoreScope], ["none", "complete", "package"]);
  const shard = await scan(fakeRun(report([mutant("CaughtMutant")])), { shard: "0/4" });
  assert.deepEqual([shard.coverage, shard.scoreScope], ["partial", "shard"]);
  const slow = await scan(fakeRun(report([mutant("Timeout")]), { exitCode: 3, findings: "present" }));
  assert.deepEqual([slow.execution, slow.findings, slow.coverage], ["completed", "none", "partial"]);
});

test("a failed baseline, a missing or broken report, and a disagreeing exit code are tool failures", async () => {
  const baseline = report([]);
  baseline.outcomes[0].summary = "Failure";
  const failing = await scan(fakeRun(baseline, { execution: "failed", exitCode: 4 }));
  assert.deepEqual([failing.execution, failing.findings, failing.error], ["failed", "unknown", "unmutated baseline did not pass"]);
  const missing = await scan(fakeRun(null));
  assert.equal(missing.execution, "failed");
  const broken = await scan(fakeRun("{not json"));
  assert.equal(broken.execution, "failed");
  const disagree = await scan(fakeRun(report([mutant("MissedMutant")]), { exitCode: 0 }));
  assert.match(disagree.error, /does not match/);
  // A normal exit must have finished every discovered mutant.
  const short = await scan(fakeRun(report([mutant("CaughtMutant")]), {}, list(3)));
  assert.match(short.error, /normal exit after 1 of 3/);
});

test("unclassified mutant failures are never a clean or complete result", async () => {
  const record = await scan(fakeRun(report([mutant("CaughtMutant", 1), mutant("Failure", 2)]), { exitCode: 0 }));
  assert.deepEqual([record.execution, record.findings, record.coverage], ["failed", "unknown", "unknown"]);
  assert.match(record.error, /1 mutant outcomes could not be classified/);
});

test("an exhausted budget or a cancel keeps the tested part and the remaining count, never a package score", async () => {
  // As upstream writes it: total_mutants is 2 (finished), the discovered list has 10.
  const partial = report([mutant("CaughtMutant", 1), mutant("MissedMutant", 2)]);
  const record = await scan(fakeRun(partial, { execution: "timeout", exitCode: null }, list(10)), { budgetSeconds: 30 });
  assert.deepEqual([record.execution, record.coverage, record.findings, record.scoreScope], ["timeout", "partial", "present", "partial"]);
  assert.equal(record.timeoutSeconds, 30);
  assert.deepEqual([record.completed, record.discovered, record.notRun], [2, 10, 8]);
  assert.match(record.error, /budget exhausted after 2 of 10 mutants; 8 not run/);
  const cancelled = await scan(fakeRun(partial, { execution: "cancelled", exitCode: null }, list(10)));
  assert.match(cancelled.error, /cancelled after 2 of 10/);
});

test("package budgets fit the job deadline and keep a reserve for the artifact", () => {
  assert.equal(packageBudget({ policySeconds: 1800, packages: 2, packagesLeft: 2 }), 900);
  // 20 minutes left, 2 minutes reserve, two packages: 540 s each, under the 900 s share.
  assert.equal(packageBudget({ policySeconds: 1800, packages: 2, packagesLeft: 2, deadline: 1200, now: 0 }), 540);
  assert.equal(packageBudget({ policySeconds: 1800, packages: 2, packagesLeft: 1, deadline: 3600, now: 0 }), 900);
  assert.ok(packageBudget({ policySeconds: 1800, packages: 2, packagesLeft: 1, deadline: 100, now: 0 }) < 60);
  // Self-test (two fixtures) plus the pilot budget stays inside the 40-minute job with time for setup.
  assert.ok(2 * SELF_TEST_SECONDS + 1800 + 120 < 40 * 60);
});

test("provenance records the source commit, tree and whether the checkout is clean", () => {
  const answers = { "rev-parse HEAD": "a".repeat(40), "rev-parse HEAD^{tree}": "b".repeat(40), "status --porcelain --untracked-files=no": "" };
  assert.deepEqual(provenance("/repo", (args) => answers[args.join(" ")]),
    { sourceCommit: "a".repeat(40), sourceTree: "b".repeat(40), sourceClean: true });
});

test("a disabled cargo-mutants installs nothing", async () => {
  const disabled = { ...policy, tools: policy.tools.map((tool) => tool.id === "cargo-mutants" ? { ...tool, mode: "disabled" } : tool) };
  assert.equal(await install(disabled, "/nonexistent", { fetchImpl: () => { throw new Error("no download expected"); } }), null);
});
