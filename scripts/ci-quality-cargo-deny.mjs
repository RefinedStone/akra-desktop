#!/usr/bin/env node
// cargo-deny dependency policy check (#3096). Runs through the common quality contract
// (ci-quality-bench.mjs): pinned binary, separate execution/findings/coverage states.
// The policy file (deny.toml) comes from the trusted harness checkout, never from the scanned tree.
import { createHash } from "node:crypto";
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, isAbsolute, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { compareText, fixedSystemGit, installArchive, policyDigest, prefixLines, runTool, workflowWarning } from "./ci-quality-bench.mjs";
import { appendRunRecord, collector, findTool as findPolicyTool, isMain, loadPolicy, selfTestBinary, stepExitCode, writeStepSummary } from "./ci-quality-cli.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
export const TRUSTED_CONFIG = join(HERE, "..", "deny.toml");
// cargo-deny sets one exit code bit for each check that has errors.
export const CHECK_BITS = { advisories: 1, bans: 2, licenses: 4, sources: 8 };
// An advisory database older than this is stale: a scan with it is a tool failure, not a clean result.
export const MAX_DATABASE_AGE_DAYS = 7;

const findTool = (policy) => findPolicyTool(policy, "cargo-deny");

/** Tool environment without any GitHub token. Registry and advisory database reads are anonymous. */
export function tokenFreeEnvironment(environment = process.env) {
  const copy = { ...environment };
  for (const name of ["GITHUB_TOKEN", "GH_TOKEN", "ACTIONS_RUNTIME_TOKEN", "ACTIONS_ID_TOKEN_REQUEST_TOKEN", "CARGO_REGISTRY_TOKEN"]) {
    delete copy[name];
  }
  return copy;
}

/** The toolchain channel of the trusted harness checkout (rust-toolchain.toml next to deny.toml). */
export function trustedToolchain(path = join(HERE, "..", "rust-toolchain.toml")) {
  // A TOML channel is a single-line string. Do not let whitespace matching span lines.
  for (const line of readFileSync(path, "utf8").split("\n")) {
    const match = /^channel[ \t]*=[ \t]*"([^"\r\n]+)"/.exec(line.trimStart());
    if (match) return match[1];
  }
  throw new Error(`no toolchain channel in ${path}`);
}

/**
 * Cargo environment that the scanned tree cannot change: no inherited CARGO_* or RUSTUP_TOOLCHAIN
 * variable, the trusted toolchain (RUSTUP_TOOLCHAIN wins over a rust-toolchain file in the tree), and a
 * CARGO_HOME owned by the harness. RUSTUP_HOME stays, so the installed toolchains are found.
 */
export function cargoEnvironment({ toolchain, cargoHome, environment = process.env }) {
  const copy = tokenFreeEnvironment(environment);
  for (const name of Object.keys(copy)) {
    if (name === "CARGO" || name.startsWith("CARGO_") || name === "RUSTUP_TOOLCHAIN" || name === "RUSTC" || name.startsWith("RUSTC_")
      || name === "RUSTFLAGS" || name === "RUSTDOCFLAGS") delete copy[name];
  }
  return { ...copy, RUSTUP_TOOLCHAIN: toolchain, CARGO_HOME: cargoHome, CARGO_TERM_COLOR: "never" };
}

/**
 * Cargo reads `.cargo/config` and `.cargo/config.toml` from the working directory and every parent.
 * The scan runs in the scanned tree, so a config file there could change the registry, the network or
 * the commands that Cargo runs. Such a tree is refused, not scanned. Returns the files found.
 */
export function untrustedCargoConfig(root) {
  return [".cargo/config", ".cargo/config.toml"].filter((path) => existsSync(join(root, path)));
}

/** A harness-owned CARGO_HOME. Config and credential files in it (for example from a restored cache) are removed. */
export function prepareCargoHome(cargoHome) {
  mkdirSync(cargoHome, { recursive: true });
  for (const name of ["config", "config.toml", "credentials", "credentials.toml"]) rmSync(join(cargoHome, name), { force: true });
  const registry = join(cargoHome, "registry", "cache");
  const databases = join(cargoHome, "advisory-dbs");
  // Cache evidence for warm/cold comparison: what was already there before this run.
  return { registryCached: existsSync(registry) && readdirSync(registry).length > 0,
    databaseCached: existsSync(databases) && readdirSync(databases).some((name) => name.startsWith("advisory-db-")) };
}

export const DEFAULT_CARGO_HOME = () => process.env.AKRA_CI_QUALITY_CARGO_HOME || join(tmpdir(), "akra-quality-cargo-home");

/** Checks run in this order with these arguments; the graph is never changed (--locked). */
export const checkArgs = ({ config, manifest = null, metadata = null }) => ["--locked", "--offline", "--format", "json",
  "--color", "never", "--config", config, ...(manifest ? ["--manifest-path", manifest] : []),
  ...(metadata ? ["--metadata-path", metadata] : []), "check", ...Object.keys(CHECK_BITS)];

export async function install(policy, directory, options) {
  const tool = findTool(policy);
  if (tool.mode === "disabled") return null;
  if (!tool.download) throw new Error("cargo-deny needs a download entry");
  const folder = `cargo-deny-${tool.version}-x86_64-unknown-linux-musl`;
  const path = await installArchive({ url: tool.download, pin: tool.pin, binary: join(folder, "cargo-deny") }, directory, options);
  const target = join(directory, "cargo-deny");
  renameSync(path, target);
  rmSync(join(directory, folder), { recursive: true, force: true });
  return target;
}

/** Parses cargo-deny JSON lines (stderr). Lines that are not JSON are kept apart as plain text. */
export function parseOutput(text) {
  const diagnostics = [];
  const logs = [];
  const plain = [];
  let summary = null;
  for (const line of text.split(/\r\n|\r|\n/)) {
    if (!line.trim()) continue;
    let entry;
    try { entry = JSON.parse(line); } catch { plain.push(line); continue; }
    if (entry?.type === "diagnostic") diagnostics.push(entry.fields ?? {});
    else if (entry?.type === "summary") summary = entry.fields ?? {};
    else if (entry?.type === "log") logs.push(entry.fields ?? {});
    else plain.push(line);
  }
  return { diagnostics, logs, plain, summary };
}

/** The exit code that the summary implies: one bit for each check with errors. */
export const expectedExitCode = (summary) => Object.entries(CHECK_BITS)
  .reduce((code, [check, bit]) => code | ((summary?.[check]?.errors ?? 0) > 0 ? bit : 0), 0);

const isCount = (value) => Number.isInteger(value) && value >= 0;

/**
 * Result contract. The summary must name all four checks with numeric counts, the error diagnostics
 * must add up to the summary errors, there must be no ERROR log, and the exit code bits must match.
 * Returns the first problem, or null. Any problem makes the result untrusted (a tool failure).
 */
export function contractProblem(parsed, exitCode) {
  if (!parsed.summary) return "cargo-deny wrote no summary";
  const missing = Object.keys(CHECK_BITS).filter((check) => !isCount(parsed.summary[check]?.errors) || !isCount(parsed.summary[check]?.warnings));
  if (missing.length) return `cargo-deny summary has no numeric counts for ${missing.join(", ")}`;
  const logErrors = parsed.logs.filter((log) => log.level === "ERROR");
  if (logErrors.length) return `cargo-deny logged ${logErrors.length} errors`;
  const summaryErrors = Object.keys(CHECK_BITS).reduce((sum, check) => sum + parsed.summary[check].errors, 0);
  const diagnosticErrors = parsed.diagnostics.filter((diagnostic) => diagnostic.severity === "error").length;
  if (summaryErrors !== diagnosticErrors) return `cargo-deny reported ${diagnosticErrors} error diagnostics but the summary has ${summaryErrors}`;
  // The exit code and the summary must agree; otherwise the result is not trusted.
  if (expectedExitCode(parsed.summary) !== exitCode) {
    return `cargo-deny exit code ${exitCode} does not match the summary (${expectedExitCode(parsed.summary)})`;
  }
  return null;
}

/** Flattens one error diagnostic to the fields that annotations and the run record need. */
export function normalize(diagnostic) {
  const advisory = diagnostic.advisory;
  const crate = diagnostic.graphs?.[0]?.Krate;
  return {
    code: diagnostic.code ?? "unknown",
    id: advisory?.id ?? null,
    crate: advisory?.package ?? crate?.name ?? null,
    version: crate?.version ?? null,
    message: advisory?.title ?? diagnostic.message ?? "",
  };
}

// Only the advisory ID, crate and title go to the annotation; descriptions and graphs stay out.
export const annotations = (findings) => findings.map((finding) => workflowWarning({ file: "Cargo.lock", line: 1, column: 1,
  title: `cargo-deny ${finding.code}${finding.id ? ` ${finding.id}` : ""}${finding.crate ? ` (${finding.crate})` : ""}`,
  message: finding.message }));

const sha256 = (path) => existsSync(path) ? createHash("sha256").update(readFileSync(path)).digest("hex") : null;

/** Revision and age of the fetched advisory database, or null when there is none. */
/** An optional benchmark pin must come from the trusted policy; ordinary scans still fetch latest. */
export function benchmarkDatabaseRevision(policy, revision) {
  if (revision === undefined) return undefined;
  if (typeof revision !== "string" || !/^[a-f0-9]{40}$/.test(revision)
    || revision !== policy.experiment?.cargoDenySnapshot?.advisoryRevision) {
    throw new Error("benchmark advisory revision does not match the trusted policy");
  }
  return revision;
}

function databaseDirectory(cargoHome, pinned = false) {
  const root = join(cargoHome, "advisory-dbs");
  const entries = readdirSync(root).filter((name) => name.startsWith("advisory-db-"));
  if (entries.length !== 1) return null;
  const directory = join(root, entries[0]);
  if (pinned) {
    // A checkout may mutate only the runner-owned, ordinary clone, never a link/worktree elsewhere.
    for (const path of [cargoHome, root, directory, join(directory, ".git")]) {
      const stat = lstatSync(path);
      if (!stat.isDirectory() || stat.isSymbolicLink()) return null;
    }
    if (realpathSync(root) !== join(realpathSync(cargoHome), "advisory-dbs")
      || realpathSync(directory) !== join(realpathSync(root), entries[0])
      || existsSync(join(directory, ".git", "objects", "info", "alternates"))) return null;
  }
  return directory;
}

function databaseGitEnvironment(cargoHome, environment = process.env) {
  const copy = tokenFreeEnvironment(environment);
  for (const name of Object.keys(copy)) if (name.toUpperCase().startsWith("GIT_")) delete copy[name];
  const globalConfig = join(cargoHome, "benchmark-no-global-config");
  const hooks = join(cargoHome, "benchmark-no-hooks");
  if (existsSync(globalConfig) || existsSync(hooks)) throw new Error("benchmark Git isolation path is occupied");
  return { env: { ...copy, GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: globalConfig, GIT_TERMINAL_PROMPT: "0" }, hooks };
}

/** Selects an exact commit only inside the benchmark's fresh CARGO_HOME. No force reset or cleanup. */
export function pinDatabaseRevision(cargoHome, revision, { spawn = spawnSync, timeoutMs = 240_000, environment = process.env } = {}) {
  if (!isAbsolute(cargoHome || "") || !/^[a-f0-9]{40}$/.test(revision || "")) {
    return { ok: false, error: "invalid benchmark advisory revision or Cargo home" };
  }
  try {
    const directory = databaseDirectory(cargoHome, true);
    if (!directory) return { ok: false, error: "benchmark advisory database is not an owned ordinary clone" };
    const { env, hooks } = databaseGitEnvironment(cargoHome, environment);
    const executable = fixedSystemGit();
    const git = (...args) => spawn(executable, ["-c", "core.hooksPath=" + hooks, "-c", "core.fsmonitor=false",
      "-C", directory, ...args], { cwd: cargoHome, env, encoding: "utf8", timeout: timeoutMs,
      maxBuffer: 64 * 1024, stdio: "pipe" });
    const worktree = git("rev-parse", "--show-toplevel");
    if (worktree.status !== 0 || realpathSync(worktree.stdout?.trim() || "") !== realpathSync(directory)) {
      return { ok: false, error: "benchmark advisory worktree is outside the owned clone" };
    }
    const clean = git("status", "--porcelain", "--untracked-files=all");
    if (clean.status !== 0 || clean.stdout?.trim()) return { ok: false, error: "benchmark advisory database is not clean" };
    const present = git("cat-file", "-e", revision + "^{commit}");
    if (present.status !== 0) {
      const origin = git("remote", "get-url", "origin");
      if (origin.status !== 0 || !/^https:\/\/github\.com\/RustSec\/advisory-db(?:\.git)?$/i.test(origin.stdout?.trim() || "")) {
        return { ok: false, error: "benchmark advisory database origin is not trusted" };
      }
      if (git("fetch", "--no-tags", "origin", revision).status !== 0) {
        return { ok: false, error: "benchmark advisory revision could not be fetched" };
      }
    }
    if (git("checkout", "--detach", revision).status !== 0) return { ok: false, error: "benchmark advisory revision could not be selected" };
    const head = git("rev-parse", "HEAD");
    const after = git("status", "--porcelain", "--untracked-files=all");
    if (head.status !== 0 || head.stdout?.trim() !== revision || after.status !== 0 || after.stdout?.trim()) {
      return { ok: false, error: "benchmark advisory revision was not preserved" };
    }
    return { ok: true };
  } catch {
    return { ok: false, error: "benchmark advisory database could not be pinned" };
  }
}

export function databaseState({ cargoHome = DEFAULT_CARGO_HOME(), now = new Date(), verifyClean = false } = {}) {
  try {
    const directory = databaseDirectory(cargoHome, verifyClean);
    if (!directory) return null;
    const isolated = verifyClean ? databaseGitEnvironment(cargoHome) : null;
    const args = isolated ? ["-c", "core.hooksPath=" + isolated.hooks, "-c", "core.fsmonitor=false"] : [];
    const options = { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"],
      ...(isolated ? { env: isolated.env, timeout: 15_000, maxBuffer: 64 * 1024 } : {}) };
    const executable = fixedSystemGit();
    const [revision, date] = execFileSync(executable, [...args, "-C", directory, "log", "-1", "--format=%H %cI"],
      options).trim().split(" ");
    const clean = verifyClean ? execFileSync(executable, [...args, "-C", directory, "status", "--porcelain", "--untracked-files=all"], options).trim() === "" : undefined;
    return { revision, date, ageDays: (now - new Date(date)) / 86_400_000, ...(verifyClean ? { clean } : {}) };
  } catch { return null; }
}

/** Installs the trusted toolchain, downloads the crates of the locked graph and the advisory database. No build, no token. */
export function prepare(binary, root, config, { env, timeoutMs = 240_000, spawn = spawnSync, expectedDatabaseRevision } = {}) {
  const started = performance.now();
  if (expectedDatabaseRevision !== undefined && !/^[a-f0-9]{40}$/.test(expectedDatabaseRevision)) {
    return { ok: false, seconds: 0, error: "invalid benchmark advisory revision" };
  }
  const run = (command, args) => spawn(command, args, { cwd: root, env, timeout: timeoutMs, stdio: "pipe" });
  // The trusted toolchain is installed here (a no-op when present), so its time is part of the preparation.
  // rustup runs outside the scanned tree and with its own CARGO_HOME (it checks its install location there).
  const toolchain = spawn("rustup", ["toolchain", "install", env.RUSTUP_TOOLCHAIN, "--profile", "minimal"],
    { cwd: tmpdir(), env: tokenFreeEnvironment(), timeout: timeoutMs, stdio: "pipe" });
  if (toolchain.status !== 0) return { ok: false, seconds: (performance.now() - started) / 1000, error: "trusted toolchain install failed" };
  const crates = run("cargo", ["fetch", "--locked"]);
  if (crates.status !== 0) return { ok: false, seconds: (performance.now() - started) / 1000, error: "cargo fetch --locked failed" };
  const database = run(binary, ["--locked", "--config", config, "fetch", "db"]);
  if (database.status !== 0) return { ok: false, seconds: (performance.now() - started) / 1000, error: "advisory database fetch failed" };
  if (expectedDatabaseRevision !== undefined) {
    const pinned = pinDatabaseRevision(env.CARGO_HOME, expectedDatabaseRevision, { spawn, timeoutMs, environment: env });
    if (!pinned.ok) return { ...pinned, seconds: (performance.now() - started) / 1000 };
  }
  return { ok: true, seconds: (performance.now() - started) / 1000 };
}

const failure = (record, error) => ({ ...record, execution: "failed", findings: "unknown", coverage: "unknown", error });

/** Checks the locked crate graph of <root> against the trusted policy and returns a run record. */
export async function scan(policy, root, binary, {
  config = TRUSTED_CONFIG, runToolImpl = runTool, prepareImpl = prepare, databaseImpl = databaseState,
  metadataPath = null, write = (line) => console.log(line), cargoHome = DEFAULT_CARGO_HOME(), toolchain = trustedToolchain(),
  installSeconds = 0, expectedDatabaseRevision,
} = {}) {
  const tool = findTool(policy);
  const started = performance.now();
  const lock = join(root, "Cargo.lock");
  const lockBefore = sha256(lock);
  const base = { tool: tool.id, publish: "not-attempted", seconds: 0, toolchain };
  // End-to-end time (install + prepare + check) is what the A/B budget uses; `seconds` stays the pure check time.
  const finish = (record) => ({ ...record, installSeconds, totalSeconds: installSeconds + (performance.now() - started) / 1000 });
  try { benchmarkDatabaseRevision(policy, expectedDatabaseRevision); }
  catch { return finish(failure(base, "benchmark advisory revision does not match the trusted policy")); }
  if (expectedDatabaseRevision !== undefined && !isAbsolute(cargoHome)) {
    return finish(failure(base, "benchmark Cargo home must be an absolute owned directory"));
  }
  if (!metadataPath && !lockBefore) return finish(failure(base, "no Cargo.lock to check"));
  const configFiles = untrustedCargoConfig(root);
  if (configFiles.length) return finish(failure(base, `the scanned tree has Cargo config (${configFiles.join(", ")}); refused`));
  const cache = prepareCargoHome(cargoHome);
  const env = cargoEnvironment({ toolchain, cargoHome });
  const prepared = metadataPath ? { ok: true, seconds: 0 } : prepareImpl(binary, root, config, { env,
    ...(expectedDatabaseRevision === undefined ? {} : { expectedDatabaseRevision }) });
  const ready = { ...base, prepareSeconds: prepared.seconds, cache };
  if (!prepared.ok) return finish(failure(ready, prepared.error));
  const pinned = expectedDatabaseRevision !== undefined;
  const database = databaseImpl({ cargoHome, ...(pinned ? { verifyClean: true } : {}) });
  if (!database) return finish(failure(ready, "no advisory database"));
  if (pinned && (database.revision !== expectedDatabaseRevision || database.clean !== true)) {
    return finish(failure({ ...ready, database }, "benchmark advisory revision is missing, changed or not clean"));
  }
  if (pinned && (!Number.isFinite(database.ageDays) || database.ageDays < 0 || !Number.isFinite(Date.parse(database.date)))) {
    return finish(failure({ ...ready, database }, "benchmark advisory database freshness is unknown"));
  }
  if (!(database.ageDays <= MAX_DATABASE_AGE_DAYS)) {
    return finish(failure({ ...ready, database }, `advisory database is stale (${database.ageDays.toFixed(1)} days)`));
  }
  const out = collector();
  const err = collector();
  const args = metadataPath ? checkArgs({ config, metadata: metadataPath }) : checkArgs({ config, manifest: join(root, "Cargo.toml") });
  const record = { ...ready, ...await runToolImpl(tool, binary, args, { stdout: out.stream, stderr: err.stream, cwd: root, env }), database };
  if (pinned) {
    const after = databaseImpl({ cargoHome, verifyClean: true });
    record.database = { ...database, expectedRevision: expectedDatabaseRevision, unchanged: false, registryIdentity: null };
    if (!after || after.revision !== expectedDatabaseRevision || after.clean !== true || after.date !== database.date
      || !(after.ageDays >= 0 && after.ageDays <= MAX_DATABASE_AGE_DAYS)) {
      return finish(record.execution === "completed"
        ? failure(record, "benchmark advisory database changed during the check")
        : { ...record, coverage: "unknown", error: "benchmark advisory database changed during the check" });
    }
    record.database.unchanged = true;
  }
  const parsed = parseOutput(err.text());
  // Plain text never reaches the log unprefixed, so it cannot start a workflow command.
  prefixLines(parsed.plain.join("\n"), "cargo-deny: ", write);
  if (record.execution !== "completed") return finish({ ...record, coverage: "unknown" });
  const problem = contractProblem(parsed, record.exitCode);
  if (problem) return finish(failure(record, problem));
  if (!metadataPath && sha256(lock) !== lockBefore) return finish(failure(record, "Cargo.lock changed during the check"));
  const findings = parsed.diagnostics.filter((diagnostic) => diagnostic.severity === "error").map(normalize);
  const warnings = parsed.diagnostics.filter((diagnostic) => diagnostic.severity === "warning");
  annotations(findings).forEach(write);
  const count = (items, key) => Object.fromEntries([...new Set(items.map(key))].sort(compareText).map((value) => [value, items.filter((item) => key(item) === value).length]));
  // Without the crates.io index the yanked check cannot run for every crate: coverage is partial.
  const indexFailures = warnings.filter((warning) => warning.code === "index-failure").length;
  return finish({
    ...record,
    coverage: indexFailures ? "partial" : "complete",
    findingCount: findings.length,
    codes: count(findings, (finding) => finding.code),
    warnings: count(warnings, (warning) => warning.code ?? "unknown"),
    checks: Object.fromEntries(Object.keys(CHECK_BITS).map((check) => [check, { errors: parsed.summary[check]?.errors ?? 0,
      warnings: parsed.summary[check]?.warnings ?? 0 }])),
    results: findings.map(({ code, id, crate, version }) => ({ code, id, crate, version })),
    lockUnchanged: metadataPath ? null : true,
  });
}

// Isolated fixture: a synthetic `cargo metadata` graph, so nothing is downloaded, built or run.
// The positive graph has a crate version with known RustSec advisories, a GPL crate, a crate from an
// unknown git source and two versions of one crate. The negative graph has only the private root crate.
const REGISTRY = "registry+https://github.com/rust-lang/crates.io-index";
const fixturePackage = (directory, name, version, source, license, publish = null) => ({
  name, version, id: source ? `${source}#${name}@${version}` : `path+file://${directory}#${name}@${version}`,
  license, license_file: null, description: null, source, dependencies: [], features: {},
  targets: [{ kind: ["lib"], crate_types: ["lib"], name, src_path: join(directory, "src", "lib.rs"), edition: "2021",
    doc: true, doctest: true, test: true }],
  manifest_path: source ? join(directory, "registry", `${name}-${version}`, "Cargo.toml") : join(directory, "Cargo.toml"),
  metadata: null, publish, authors: [], categories: [], keywords: [], readme: null, repository: null, homepage: null,
  documentation: null, edition: "2021", links: null, default_run: null, rust_version: null,
});

export function fixtureMetadata(directory, positive) {
  const root = fixturePackage(directory, "fixture", "0.1.0", null, null, []);
  const dependencies = positive ? [
    fixturePackage(directory, "smallvec", "0.6.9", REGISTRY, "MIT OR Apache-2.0"),
    fixturePackage(directory, "gplcrate", "1.0.0", REGISTRY, "GPL-3.0-only"),
    fixturePackage(directory, "gitdep", "0.1.0", `git+https://example.invalid/gitdep?rev=1#${"a".repeat(40)}`, "MIT"),
    fixturePackage(directory, "dupe", "1.0.0", REGISTRY, "MIT"),
    fixturePackage(directory, "dupe", "2.0.0", REGISTRY, "MIT"),
  ] : [];
  root.dependencies = dependencies.map((dependency) => ({ name: dependency.name, source: dependency.source, req: `=${dependency.version}`,
    kind: null, rename: null, optional: false, uses_default_features: true, features: [], target: null, registry: null }));
  return {
    packages: [root, ...dependencies], workspace_members: [root.id], workspace_default_members: [root.id],
    resolve: {
      root: root.id,
      nodes: [{ id: root.id, dependencies: dependencies.map((dependency) => dependency.id), features: [],
        deps: dependencies.map((dependency) => ({ name: `${dependency.name}_${dependency.version.split(".")[0]}`, pkg: dependency.id,
          dep_kinds: [{ kind: null, target: null }] })) },
      ...dependencies.map((dependency) => ({ id: dependency.id, dependencies: [], deps: [], features: [] }))],
    },
    target_directory: join(directory, "target"), version: 1, workspace_root: directory, metadata: null,
  };
}

// Expected error codes of the positive graph, one per check that must fail.
export const EXPECTED_POSITIVE = { vulnerability: "advisories", rejected: "licenses", "source-not-allowed": "sources" };

/** Runs the pinned binary against the fixtures. A missed check or a noisy negative is a tool failure. */
export async function selfTest(policy, binary, options = {}) {
  // Same contract as install: a disabled tool is skipped, not reported as a broken tool.
  if (findTool(policy).mode === "disabled") return null;
  const directory = mkdtempSync(join(tmpdir(), "akra-cargo-deny-fixture-"));
  try {
    mkdirSync(join(directory, "src"));
    writeFileSync(join(directory, "Cargo.toml"), "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n");
    writeFileSync(join(directory, "src", "lib.rs"), "");
    // A lock file of the root crate alone, so the locked, offline crate fetch has nothing to do.
    writeFileSync(join(directory, "Cargo.lock"), "version = 4\n\n[[package]]\nname = \"fixture\"\nversion = \"0.1.0\"\n");
    const results = {};
    for (const positive of [true, false]) {
      const name = positive ? "positive" : "negative";
      const metadataPath = join(directory, `${name}.json`);
      writeFileSync(metadataPath, JSON.stringify(fixtureMetadata(directory, positive)));
      const record = await scan(policy, directory, binary, { ...options, metadataPath, write: () => {} });
      results[name] = { execution: record.execution, findings: record.findings, codes: record.codes ?? {}, warnings: record.warnings ?? {},
        error: record.error };
      if (record.execution !== "completed" || record.findings !== (positive ? "present" : "none")) {
        throw new Error(`self-test ${name}: expected findings ${positive ? "present" : "none"}, got ${record.execution}/${record.findings} ${record.error ?? ""}`);
      }
      if (positive) {
        const missed = Object.keys(EXPECTED_POSITIVE).filter((code) => !record.codes[code]);
        if (missed.length) throw new Error(`self-test positive: missed ${missed.join(", ")}`);
        if (!record.warnings.duplicate) throw new Error("self-test positive: missed the duplicate version warning");
        if (!record.results.some((result) => /^RUSTSEC-\d{4}-\d{4}$/.test(result.id ?? ""))) throw new Error("self-test positive: no RustSec ID");
      }
    }
    results.cargoConfig = await refusesCargoConfig(policy, binary, options);
    results.toolchain = await ignoresTreeToolchain(policy, binary, options);
    return results;
  } finally { rmSync(directory, { recursive: true, force: true }); }
}

// A one-crate tree with no dependencies: the locked crate fetch has nothing to download.
const tinyTree = () => {
  const root = mkdtempSync(join(tmpdir(), "akra-cargo-deny-tree-"));
  mkdirSync(join(root, "src"));
  writeFileSync(join(root, "Cargo.toml"), "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n");
  writeFileSync(join(root, "src", "lib.rs"), "");
  writeFileSync(join(root, "Cargo.lock"), "version = 4\n\n[[package]]\nname = \"fixture\"\nversion = \"0.1.0\"\n");
  return root;
};

/** A tree with `.cargo/config.toml` (here: a source replacement) is refused before Cargo runs. */
async function refusesCargoConfig(policy, binary, options) {
  const root = tinyTree();
  try {
    mkdirSync(join(root, ".cargo"));
    writeFileSync(join(root, ".cargo", "config.toml"), "[source.crates-io]\nreplace-with = \"fixture\"\n[source.fixture]\nlocal-registry = \"/nonexistent\"\n");
    let prepared = 0;
    const record = await scan(policy, root, binary, { ...options, prepareImpl: () => { prepared += 1; return { ok: true, seconds: 0 }; }, write: () => {} });
    if (record.execution !== "failed" || !/refused/.test(record.error ?? "") || prepared) {
      throw new Error(`self-test cargo config: expected a refusal before Cargo runs, got ${record.execution} ${record.error ?? ""}`);
    }
    return { execution: record.execution, error: record.error };
  } finally { rmSync(root, { recursive: true, force: true }); }
}

/** A rust-toolchain.toml in the tree that names a toolchain that does not exist must not change the run. */
async function ignoresTreeToolchain(policy, binary, options) {
  const root = tinyTree();
  try {
    writeFileSync(join(root, "rust-toolchain.toml"), "[toolchain]\nchannel = \"0.0.0-akra-untrusted-fixture\"\n");
    const record = await scan(policy, root, binary, { ...options, write: () => {} });
    if (record.execution !== "completed" || record.findings !== "none") {
      throw new Error(`self-test toolchain: the tree's rust-toolchain.toml changed the run (${record.execution} ${record.error ?? ""})`);
    }
    return { execution: record.execution, findings: record.findings, toolchain: record.toolchain };
  } finally { rmSync(root, { recursive: true, force: true }); }
}

export async function main(args) {
  const [command, ...rest] = args;
  const policy = loadPolicy();
  const tool = findTool(policy);
  if (command === "install") {
    if (!rest[0]) throw new Error("usage: install <directory>");
    const started = performance.now();
    const installed = await install(policy, rest[0]);
    // The scan adds this to its end-to-end time, so the A/B budget includes the download.
    writeFileSync(join(rest[0], "cargo-deny-install.json"), JSON.stringify({ seconds: (performance.now() - started) / 1000 }) + "\n");
    console.log(installed ? "installed cargo-deny" : "cargo-deny is disabled; nothing installed");
  } else if (command === "self-test") {
    console.log(JSON.stringify(await selfTest(policy, selfTestBinary(rest[0], "cargo-deny"))));
  } else if (command === "scan") {
    const [binDirectory, root, flag, revision] = rest;
    if (!binDirectory || !root || (rest.length !== 2 && (rest.length !== 4 || flag !== "--database-revision"))) {
      throw new Error("usage: scan <bin-directory> <source-root> [--database-revision <trusted-commit>]");
    }
    const expectedDatabaseRevision = benchmarkDatabaseRevision(policy, revision);
    if (expectedDatabaseRevision !== undefined && !isAbsolute(process.env.AKRA_CI_QUALITY_CARGO_HOME || "")) {
      throw new Error("benchmark scan requires an explicit owned Cargo home");
    }
    if (tool.mode === "disabled") { console.log("cargo-deny is disabled in the trusted policy"); return; }
    const scanned = execFileSync(fixedSystemGit(), ["-C", root, "rev-parse", "HEAD"], { encoding: "utf8" }).trim();
    const installRecord = join(resolve(binDirectory), "cargo-deny-install.json");
    const installSeconds = existsSync(installRecord) ? JSON.parse(readFileSync(installRecord, "utf8")).seconds ?? 0 : 0;
    const record = { ...await scan(policy, resolve(root), join(resolve(binDirectory), "cargo-deny"), { installSeconds, expectedDatabaseRevision }),
      policyDigest: policyDigest(policy),
      commit: scanned, runId: process.env.GITHUB_RUN_ID, attempt: process.env.GITHUB_RUN_ATTEMPT };
    appendRunRecord(record);
    const codes = Object.entries(record.codes ?? {}).map(([code, n]) => `${code} ${n}`).join(", ") || "none";
    const checks = Object.entries(record.checks ?? {}).map(([check, n]) => `${check} ${n.errors}/${n.warnings}`).join(", ") || "none";
    const summary = [`### cargo-deny ${tool.version} (${tool.mode})`, "",
      `- execution: ${record.execution}, findings: ${record.findings} (${record.findingCount ?? 0}: ${codes})${record.error ? `, error: ${record.error}` : ""}`,
      `- checks (errors/warnings): ${checks}`,
      `- coverage: ${record.coverage}; advisory database ${record.database?.revision?.slice(0, 12) ?? "none"} (${record.database ? `${record.database.ageDays.toFixed(1)} days old` : "missing"})`,
      `- time: install ${(record.installSeconds ?? 0).toFixed(1)} s, prepare ${(record.prepareSeconds ?? 0).toFixed(1)} s, check ${(record.seconds ?? 0).toFixed(1)} s, end-to-end ${(record.totalSeconds ?? 0).toFixed(1)} s`,
      `- cache before the run: registry ${record.cache?.registryCached ? "hit" : "miss"}, advisory database ${record.cache?.databaseCached ? "hit" : "miss"}; toolchain ${record.toolchain}`, ""].join("\n");
    console.log(summary);
    writeStepSummary(summary);
    // Advisory: findings never fail the step. A tool failure does.
    process.exitCode = stepExitCode(tool, record);
  } else {
    throw new Error("usage: ci-quality-cargo-deny.mjs <install|self-test|scan>");
  }
}
if (isMain(import.meta.url)) {
  await main(process.argv.slice(2));
}
