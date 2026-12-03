#!/usr/bin/env node
// cargo-mutants pilot (#3105): test strength of selected crates. Manual and weekly only, never on a PR.
// Runs through the common quality contract (ci-quality-bench.mjs): pinned binary, separate
// execution/findings/coverage states. Mutated code exists only in cargo-mutants' temporary copies.
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { PassThrough } from "node:stream";
import { fileURLToPath, pathToFileURL } from "node:url";
import { installArchive, policyDigest, prefixLines, runTool, validatePolicy, workflowWarning } from "./ci-quality-bench.mjs";

const DEFAULT_POLICY = join(dirname(fileURLToPath(import.meta.url)), "ci-quality-policy.json");
// Pilot scope from #3105: pure crates with fast, deterministic tests and no OS, network or provider access.
export const PILOT_PACKAGES = ["akra-issue-core", "akra-verification"];
// A scheduled run tests one round-robin shard per package, so one run stays inside the job budget.
export const DEFAULT_SHARDS = 4;
// Job deadline plan (40 min job): setup and install about 2 min, self-test at most 2 x 3 min, pilot at most
// 30 min (policy), artifact upload. The workflow also passes an absolute deadline; see packageBudget().
export const SELF_TEST_SECONDS = 180;
const DEADLINE_RESERVE_SECONDS = 120;
const MINIMUM_PACKAGE_SECONDS = 60;
const SUMMARIES = ["Success", "CaughtMutant", "MissedMutant", "Unviable", "Timeout", "Failure"];

const findTool = (policy) => {
  const tool = policy.tools.find((entry) => entry.id === "cargo-mutants");
  if (!tool) throw new Error("the policy has no cargo-mutants entry");
  return tool;
};

/** Shard "k/n" (cargo-mutants counts k from 0) for the current week, so four weekly runs cover every mutant once. */
export function weeklyShard(now = Date.now(), shards = DEFAULT_SHARDS) {
  const week = Math.floor(now / (7 * 24 * 3600 * 1000));
  return `${week % shards}/${shards}`;
}

/** "all" (or empty) runs every mutant of the package; otherwise k/n with 0 <= k < n. */
export function parseShard(value) {
  if (value === "all") return null;
  const match = /^(0|[1-9]\d*)\/([1-9]\d*)$/.exec(value ?? "");
  if (!match || Number(match[1]) >= Number(match[2])) throw new Error(`invalid shard: ${value} (expected k/n with 0 <= k < n, or all)`);
  return value;
}

/** Arguments for one package. --no-config: a .cargo/mutants.toml in the tree cannot change the run. */
export function mutantsArgs({ packageName, shard, outputDirectory, testTimeoutSeconds = 60, buildTimeoutSeconds = 300 }) {
  return ["mutants", "--no-config", "--no-shuffle", "--colors", "never", "--baseline", "run", "--jobs", "1",
    "--timeout", String(testTimeoutSeconds), "--build-timeout", String(buildTimeoutSeconds),
    "--package", packageName, ...(shard ? ["--shard", shard, "--sharding", "round-robin"] : []), "--output", outputDirectory];
}

/**
 * Environment with the trusted toolchain and a private Cargo home. Inherited Cargo and rustc settings
 * and GitHub tokens are removed, so neither the job nor the tree can change how tests are built.
 */
export function trustedEnvironment(environment, { toolchain, cargoHome }) {
  const copy = {};
  for (const [name, value] of Object.entries(environment)) {
    if (/^(CARGO|RUSTC|RUSTDOC)/.test(name) || ["RUSTFLAGS", "RUSTDOCFLAGS", "RUSTUP_TOOLCHAIN"].includes(name)) continue;
    if (["GITHUB_TOKEN", "GH_TOKEN", "ACTIONS_RUNTIME_TOKEN", "ACTIONS_ID_TOKEN_REQUEST_TOKEN"].includes(name)) continue;
    copy[name] = value;
  }
  return { ...copy, RUSTUP_TOOLCHAIN: toolchain, CARGO_HOME: cargoHome, CARGO_TERM_COLOR: "never" };
}

/** The toolchain channel of the trusted checkout. */
export function trustedToolchain(root) {
  const lines = readFileSync(join(root, "rust-toolchain.toml"), "utf8").split("\n");
  // Line by line, so the pattern has no backtracking across whitespace runs.
  const match = lines.map((line) => /^channel = "(\d+\.\d+\.\d+)"$/.exec(line.trim())).find(Boolean);
  if (!match) throw new Error("rust-toolchain.toml has no exact channel");
  return match[1];
}

/** A repository Cargo config could change build flags or registries; the pilot refuses it. */
export function refuseCargoConfig(root) {
  for (const name of ["config", "config.toml"]) {
    if (existsSync(join(root, ".cargo", name))) throw new Error(`refusing to run: the tree has .cargo/${name}`);
  }
}

const mutantOf = (outcome) => outcome.scenario?.Mutant;

/** Stable identifier of the discovered mutant set, so shards of different sources are never combined. */
export const mutantSetDigest = (names) => `sha256:${createHash("sha256").update([...names].sort().join("\n")).digest("hex")}`;

/**
 * Validates outcomes.json against the discovered list (mutants.json) and counts each result separately.
 * A timeout is never counted as caught. upstream total_mutants counts finished mutants only, so the
 * denominator is the discovered list. Throws when the reports are not the shape cargo-mutants 27 writes.
 */
export function summarize(report, discovered) {
  if (!report || !Array.isArray(report.outcomes)) throw new Error("outcomes.json has no outcomes list");
  if (!Array.isArray(discovered) || discovered.some((entry) => typeof entry?.name !== "string")) {
    throw new Error("mutants.json has no discovered mutant list");
  }
  const names = new Set(discovered.map((entry) => entry.name));
  if (names.size !== discovered.length) throw new Error("mutants.json lists a mutant twice");
  const seen = new Set();
  const counts = { caught: 0, missed: 0, timeout: 0, unviable: 0, failure: 0 };
  let baseline = null;
  const missed = [];
  for (const outcome of report.outcomes) {
    if (!SUMMARIES.includes(outcome.summary)) throw new Error(`unknown outcome summary: ${outcome.summary}`);
    if (outcome.scenario === "Baseline") { baseline = outcome.summary; continue; }
    const mutant = mutantOf(outcome);
    if (!mutant) throw new Error("outcome has neither a baseline nor a mutant scenario");
    if (!names.has(mutant.name)) throw new Error(`outcome for a mutant that was not discovered: ${mutant.name}`);
    if (seen.has(mutant.name)) throw new Error(`two outcomes for one mutant: ${mutant.name}`);
    seen.add(mutant.name);
    const key = { CaughtMutant: "caught", MissedMutant: "missed", Timeout: "timeout", Unviable: "unviable" }[outcome.summary] ?? "failure";
    counts[key] += 1;
    if (key === "missed") {
      missed.push({ file: mutant.file, line: mutant.span?.start?.line ?? 1, function: mutant.function?.function_name ?? null,
        replacement: mutant.replacement ?? null, name: mutant.name });
    }
  }
  for (const field of ["caught", "missed", "timeout", "unviable"]) {
    if (Number.isInteger(report[field]) && report[field] !== counts[field]) {
      throw new Error(`outcomes.json ${field} total ${report[field]} does not match ${counts[field]} outcomes`);
    }
  }
  const completed = counts.caught + counts.missed + counts.timeout + counts.unviable + counts.failure;
  const scored = counts.caught + counts.missed;
  return { baseline, discovered: discovered.length, completed, notRun: discovered.length - completed, ...counts,
    // "failure" is an outcome cargo-mutants could not classify (not caught, missed, timeout or unviable).
    // Mutation score: caught / (caught + missed) of the completed mutants only. Timeouts are not scored.
    score: scored ? Number((counts.caught / scored).toFixed(4)) : null, mutantSetDigest: mutantSetDigest(names),
    missedMutants: missed };
}

/**
 * cargo-mutants exit codes: 0 nothing missed, 2 missed (no timeout), 3 any timeout (it wins over missed,
 * checked with the pinned binary), 4 baseline failed. They must agree with the report.
 */
export function exitAgrees(exitCode, summary) {
  if (exitCode === 0) return summary.missed === 0 && summary.timeout === 0;
  if (exitCode === 2) return summary.missed > 0 && summary.timeout === 0;
  if (exitCode === 3) return summary.timeout > 0;
  return false;
}

export const annotations = (summary, packageName) => summary.missedMutants.map((mutant) => workflowWarning({
  file: mutant.file, line: mutant.line, column: 1, title: `cargo-mutants missed (${packageName})`,
  message: `No test failed for: ${mutant.name}` }));

const readJson = (outputDirectory, name) => {
  const path = join(outputDirectory, "mutants.out", name);
  return existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : null;
};

/** Score scope: a partial run or one shard must never look like a package score. */
const scoreScope = (summary, shard) => (summary.notRun > 0 ? "partial" : shard ? "shard" : "package");

const collector = () => {
  const stream = new PassThrough();
  const chunks = [];
  stream.on("data", (chunk) => chunks.push(chunk));
  return { stream, text: () => Buffer.concat(chunks).toString() };
};

/** Tests one package (or one shard of it) and returns a run record. The raw mutants.out is always removed. */
export async function scanPackage(policy, root, binary, { packageName, shard, budgetSeconds, toolchain, cargoHome,
  testTimeoutSeconds, runToolImpl = runTool, write = (line) => console.log(line), environment = process.env } = {}) {
  const tool = findTool(policy);
  const outputDirectory = mkdtempSync(join(tmpdir(), "akra-mutants-out-"));
  const out = collector();
  try {
    const record = await runToolImpl({ ...tool, timeoutSeconds: budgetSeconds ?? tool.timeoutSeconds }, binary,
      mutantsArgs({ packageName, shard, outputDirectory, testTimeoutSeconds }),
      { stdout: out.stream, stderr: out.stream, cwd: root, env: trustedEnvironment(environment, { toolchain, cargoHome }) });
    // Progress lines name mutants and files only; prefix them so none can start a workflow command.
    prefixLines(out.text(), "cargo-mutants: ", write);
    const base = { ...record, package: packageName, shard, toolchain };
    let summary = null;
    try { summary = summarize(readJson(outputDirectory, "outcomes.json"), readJson(outputDirectory, "mutants.json")); } catch (error) {
      if (record.execution === "completed") {
        return { ...base, execution: "failed", findings: "unknown", coverage: "unknown", error: `report: ${error.message}` };
      }
    }
    if (summary) summary = { ...summary, scoreScope: scoreScope(summary, shard) };
    if (summary && summary.baseline !== "Success") {
      return { ...base, ...summary, execution: "failed", findings: "unknown", coverage: "unknown", error: "unmutated baseline did not pass" };
    }
    if ((record.execution === "timeout" || record.execution === "cancelled") && summary) {
      // Budget exhausted or cancelled: keep what was tested and the remaining count, never a package score.
      return { ...base, ...summary, findings: summary.missed ? "present" : "unknown", coverage: "partial",
        error: `${record.execution === "timeout" ? "budget exhausted" : "cancelled"} after ${summary.completed} of `
          + `${summary.discovered} mutants; ${summary.notRun} not run` };
    }
    if (record.execution !== "completed") {
      return { ...base, ...(summary ?? {}), findings: "unknown", coverage: "unknown",
        error: record.exitCode === 4 ? "unmutated baseline failed" : record.spawnError ?? `cargo-mutants exit code ${record.exitCode}` };
    }
    if (summary.notRun !== 0) {
      return { ...base, ...summary, execution: "failed", findings: "unknown", coverage: "unknown",
        error: `normal exit after ${summary.completed} of ${summary.discovered} discovered mutants` };
    }
    if (summary.failure > 0) {
      // upstream can exit 0 with only unclassified failures; that is not a clean result.
      return { ...base, ...summary, execution: "failed", findings: "unknown", coverage: "unknown",
        error: `${summary.failure} mutant outcomes could not be classified` };
    }
    if (!exitAgrees(record.exitCode, summary)) {
      return { ...base, ...summary, execution: "failed", findings: "unknown", coverage: "unknown",
        error: `exit code ${record.exitCode} does not match ${summary.missed} missed and ${summary.timeout} timeouts` };
    }
    annotations(summary, packageName).forEach(write);
    return { ...base, ...summary, findings: summary.missed ? "present" : "none",
      // One shard or any timeout covers only part of the package.
      coverage: !shard && summary.timeout === 0 ? "complete" : "partial" };
  } finally { rmSync(outputDirectory, { recursive: true, force: true }); }
}

export async function install(policy, directory, options) {
  const tool = findTool(policy);
  if (tool.mode === "disabled") return null;
  if (!tool.download) throw new Error("cargo-mutants needs a download entry");
  return installArchive({ url: tool.download, pin: tool.pin, binary: "cargo-mutants" }, directory, options);
}

// Isolated fixture crate. `is_adult` has a strong test (caught), `weak` has a test that checks nothing
// (missed), and `step -> 0` makes the loop never end (timeout). The failing variant has a broken baseline.
const FIXTURE_MANIFEST = "[package]\nname = \"akra-mutants-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n\n[workspace]\n";
const FIXTURE_SOURCE = [
  "pub fn is_adult(age: u32) -> bool { age >= 18 }",
  "pub fn weak(x: u32) -> u32 { x + 1 }",
  "pub fn step() -> u32 { 2 }",
  "#[cfg(test)]",
  "mod tests {",
  "    use super::*;",
  "    #[test] fn adult() { assert!(is_adult(18)); assert!(!is_adult(17)); }",
  "    #[test] fn weak_runs() { let _ = weak(1); }",
  "    #[test] fn steps() { let mut i = 0; while i < 3 { i += step(); } assert_eq!(i, 4); }",
  "}", ""].join("\n");
const FAILING_SOURCE = "pub fn one() -> u32 { 1 }\n#[cfg(test)]\nmod tests {\n    #[test] fn broken() { assert_eq!(super::one(), 2); }\n}\n";

const writeFixture = (directory, source) => {
  mkdirSync(join(directory, "src"), { recursive: true });
  writeFileSync(join(directory, "Cargo.toml"), FIXTURE_MANIFEST);
  writeFileSync(join(directory, "src", "lib.rs"), source);
};

/** Runs the pinned binary on the fixtures. Each outcome kind must appear where expected, or the tool is not trusted. */
export async function selfTest(policy, binary, { toolchain, cargoHome, runToolImpl } = {}) {
  const directory = mkdtempSync(join(tmpdir(), "akra-mutants-fixture-"));
  const options = { packageName: "akra-mutants-fixture", shard: null, toolchain, cargoHome, testTimeoutSeconds: 5,
    budgetSeconds: SELF_TEST_SECONDS, runToolImpl, write: () => {} };
  try {
    writeFixture(join(directory, "mixed"), FIXTURE_SOURCE);
    const mixed = await scanPackage(policy, join(directory, "mixed"), binary, options);
    if (mixed.execution !== "completed" || mixed.findings !== "present" || !mixed.caught || !mixed.missed || !mixed.timeout) {
      throw new Error(`self-test mixed: expected caught, missed and timeout, got ${mixed.execution} ${JSON.stringify(
        { caught: mixed.caught, missed: mixed.missed, timeout: mixed.timeout, error: mixed.error })}`);
    }
    if (mixed.coverage !== "partial") throw new Error("self-test mixed: a run with timeouts must not have complete coverage");
    writeFixture(join(directory, "failing"), FAILING_SOURCE);
    const failing = await scanPackage(policy, join(directory, "failing"), binary, options);
    if (failing.execution === "completed") throw new Error("self-test failing: a failing baseline was not a tool failure");
    return { mixed: { caught: mixed.caught, missed: mixed.missed, timeout: mixed.timeout, unviable: mixed.unviable, score: mixed.score },
      failing: { execution: failing.execution, error: failing.error } };
  } finally { rmSync(directory, { recursive: true, force: true }); }
}

/**
 * Budget for the next package: an equal share of the policy budget, cut to what is left before the job
 * deadline (minus a reserve for the summary and artifact upload) split over the packages still to run.
 */
export function packageBudget({ policySeconds, packages, packagesLeft, deadline = null, now = Date.now() / 1000 }) {
  const share = Math.floor(policySeconds / packages);
  if (deadline === null) return share;
  const left = Math.floor((deadline - now - DEADLINE_RESERVE_SECONDS) / packagesLeft);
  return Math.min(share, left);
}

/** Source provenance: weekly shards may be combined only when commit, tree and mutant set are the same. */
export function provenance(root, git = (args) => execFileSync("git", ["-C", root, ...args], { encoding: "utf8" }).trim()) {
  return { sourceCommit: git(["rev-parse", "HEAD"]), sourceTree: git(["rev-parse", "HEAD^{tree}"]),
    sourceClean: git(["status", "--porcelain", "--untracked-files=no"]) === "" };
}

const loadPolicy = (path = process.env.AKRA_CI_QUALITY_POLICY || DEFAULT_POLICY) => validatePolicy(JSON.parse(readFileSync(path, "utf8")));

const option = (args, name) => {
  const index = args.indexOf(name);
  return index === -1 ? undefined : args[index + 1];
};

export async function main(args) {
  const [command, ...rest] = args;
  const policy = loadPolicy();
  const tool = findTool(policy);
  if (command === "install") {
    if (!rest[0]) throw new Error("usage: install <directory>");
    console.log(await install(policy, rest[0]) ? "installed cargo-mutants" : "cargo-mutants is disabled; nothing installed");
    return;
  }
  if (command !== "self-test" && command !== "scan") throw new Error("usage: ci-quality-cargo-mutants.mjs <install|self-test|scan>");
  if (tool.mode === "disabled") { console.log("cargo-mutants is disabled in the trusted policy"); return; }
  const [binDirectory, root = "."] = rest.filter((value, index) => !value.startsWith("--") && !rest[index - 1]?.startsWith("--"));
  if (!binDirectory) throw new Error(`usage: ${command} <bin-directory> [source-root] [--package p] [--shard k/n]`);
  const binary = join(resolve(binDirectory), "cargo-mutants");
  const toolchain = trustedToolchain(root);
  const cargoHome = resolve(process.env.AKRA_CI_MUTANTS_CARGO_HOME || join(tmpdir(), "akra-mutants-cargo-home"));
  mkdirSync(cargoHome, { recursive: true });
  if (command === "self-test") {
    console.log(JSON.stringify(await selfTest(policy, binary, { toolchain, cargoHome })));
    return;
  }
  refuseCargoConfig(root);
  const requested = option(rest, "--package");
  const packages = requested && requested !== "all" ? [requested] : PILOT_PACKAGES;
  if (packages.some((name) => !PILOT_PACKAGES.includes(name))) throw new Error(`package outside the pilot scope: ${requested}`);
  const shard = parseShard(option(rest, "--shard") || weeklyShard());
  const shardLabel = shard ?? "all";
  const deadline = process.env.AKRA_CI_MUTANTS_DEADLINE ? Number(process.env.AKRA_CI_MUTANTS_DEADLINE) : null;
  if (deadline !== null && !Number.isFinite(deadline)) throw new Error("AKRA_CI_MUTANTS_DEADLINE must be epoch seconds");
  const source = provenance(root);
  const results = process.env.AKRA_CI_QUALITY_RESULTS || "artifacts/ci-quality";
  mkdirSync(results, { recursive: true });
  const lines = [`### cargo-mutants ${tool.version} (${tool.mode}, shard ${shardLabel})`, "",
    `source \`${source.sourceCommit.slice(0, 12)}\` tree \`${source.sourceTree.slice(0, 12)}\`, toolchain ${toolchain}`, "",
    "| package | execution | done / found | caught | missed | timeout | unviable | failure | score (scope) | coverage | seconds |",
    "|---|---|---:|---:|---:|---:|---:|---:|---|---|---:|"];
  let failed = false;
  for (const [index, packageName] of packages.entries()) {
    const budgetSeconds = packageBudget({ policySeconds: tool.timeoutSeconds, packages: packages.length,
      packagesLeft: packages.length - index, deadline });
    const scanned = budgetSeconds < MINIMUM_PACKAGE_SECONDS
      // No time left before the job deadline: record the package as not run instead of losing it.
      ? { tool: tool.id, version: tool.version, mode: tool.mode, execution: "timeout", findings: "unknown", coverage: "unknown",
        publish: "not-attempted", package: packageName, shard, toolchain, seconds: 0, error: "no budget left before the job deadline; package not run" }
      : await scanPackage(policy, root, binary, { packageName, shard, budgetSeconds, toolchain, cargoHome });
    const record = { ...scanned, ...source, policyDigest: policyDigest(policy), runId: process.env.GITHUB_RUN_ID,
      attempt: process.env.GITHUB_RUN_ATTEMPT };
    appendFileSync(join(results, "runs.jsonl"), JSON.stringify(record) + "\n");
    failed ||= record.execution !== "completed";
    const cell = (value) => value ?? "-";
    lines.push(`| ${packageName} | ${record.execution} | ${cell(record.completed)} / ${cell(record.discovered)} | ${cell(record.caught)} | `
      + `${cell(record.missed)} | ${cell(record.timeout)} | ${cell(record.unviable)} | ${cell(record.failure)} | `
      + `${cell(record.score)} (${cell(record.scoreScope)}) | ${record.coverage} | ${(record.seconds ?? 0).toFixed(0)} |`);
    if (record.error) lines.push("", `- ${packageName}: ${record.error}`);
  }
  const summary = lines.join("\n") + "\n";
  console.log(summary);
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, summary);
  // Advisory: missed mutants never fail the job. A tool failure (baseline, crash, budget) does.
  process.exitCode = failed ? 1 : 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await main(process.argv.slice(2));
}
