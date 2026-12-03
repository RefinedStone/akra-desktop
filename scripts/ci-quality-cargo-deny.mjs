#!/usr/bin/env node
// cargo-deny dependency policy check (#3096). Runs through the common quality contract
// (ci-quality-bench.mjs): pinned binary, separate execution/findings/coverage states.
// The policy file (deny.toml) comes from the trusted harness checkout, never from the scanned tree.
import { createHash } from "node:crypto";
import { execFileSync, spawnSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { PassThrough } from "node:stream";
import { fileURLToPath, pathToFileURL } from "node:url";
import { installArchive, policyDigest, prefixLines, runTool, validatePolicy, workflowWarning } from "./ci-quality-bench.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const DEFAULT_POLICY = join(HERE, "ci-quality-policy.json");
export const TRUSTED_CONFIG = join(HERE, "..", "deny.toml");
// cargo-deny sets one exit code bit for each check that has errors.
export const CHECK_BITS = { advisories: 1, bans: 2, licenses: 4, sources: 8 };
// An advisory database older than this is stale: a scan with it is a tool failure, not a clean result.
export const MAX_DATABASE_AGE_DAYS = 7;

const findTool = (policy) => {
  const tool = policy.tools.find((entry) => entry.id === "cargo-deny");
  if (!tool) throw new Error("the policy has no cargo-deny entry");
  return tool;
};

/** Tool environment without any GitHub token. Registry and advisory database reads are anonymous. */
export function tokenFreeEnvironment(environment = process.env) {
  const copy = { ...environment };
  for (const name of ["GITHUB_TOKEN", "GH_TOKEN", "ACTIONS_RUNTIME_TOKEN", "ACTIONS_ID_TOKEN_REQUEST_TOKEN", "CARGO_REGISTRY_TOKEN"]) {
    delete copy[name];
  }
  return copy;
}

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
export function databaseState({ cargoHome = process.env.CARGO_HOME || join(homedir(), ".cargo"), now = new Date() } = {}) {
  const root = join(cargoHome, "advisory-dbs");
  if (!existsSync(root)) return null;
  const databases = readdirSync(root).filter((name) => name.startsWith("advisory-db-"));
  if (databases.length !== 1) return null;
  try {
    const [revision, date] = execFileSync("git", ["-C", join(root, databases[0]), "log", "-1", "--format=%H %cI"],
      { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim().split(" ");
    return { revision, date, ageDays: (now - new Date(date)) / 86_400_000 };
  } catch { return null; }
}

/** Downloads the crates of the locked graph and the advisory database. No build, no token. */
export function prepare(binary, root, config, { timeoutMs = 240_000 } = {}) {
  const started = performance.now();
  const run = (command, args) => spawnSync(command, args, { cwd: root, env: tokenFreeEnvironment(), timeout: timeoutMs, stdio: "pipe" });
  const crates = run("cargo", ["fetch", "--locked"]);
  if (crates.status !== 0) return { ok: false, seconds: (performance.now() - started) / 1000, error: "cargo fetch --locked failed" };
  const database = run(binary, ["--locked", "--config", config, "fetch", "db"]);
  if (database.status !== 0) return { ok: false, seconds: (performance.now() - started) / 1000, error: "advisory database fetch failed" };
  return { ok: true, seconds: (performance.now() - started) / 1000 };
}

const collector = () => {
  const stream = new PassThrough();
  const chunks = [];
  stream.on("data", (chunk) => chunks.push(chunk));
  return { stream, text: () => Buffer.concat(chunks).toString() };
};

const failure = (record, error) => ({ ...record, execution: "failed", findings: "unknown", coverage: "unknown", error });

/** Checks the locked crate graph of <root> against the trusted policy and returns a run record. */
export async function scan(policy, root, binary, {
  config = TRUSTED_CONFIG, runToolImpl = runTool, prepareImpl = prepare, databaseImpl = databaseState,
  metadataPath = null, write = (line) => console.log(line),
} = {}) {
  const tool = findTool(policy);
  const lock = join(root, "Cargo.lock");
  const lockBefore = sha256(lock);
  const base = { tool: tool.id, publish: "not-attempted", seconds: 0 };
  if (!metadataPath && !lockBefore) return failure(base, "no Cargo.lock to check");
  const prepared = metadataPath ? { ok: true, seconds: 0 } : prepareImpl(binary, root, config);
  if (!prepared.ok) return failure({ ...base, prepareSeconds: prepared.seconds }, prepared.error);
  const database = databaseImpl();
  if (!database) return failure({ ...base, prepareSeconds: prepared.seconds }, "no advisory database");
  if (!(database.ageDays <= MAX_DATABASE_AGE_DAYS)) {
    return failure({ ...base, prepareSeconds: prepared.seconds, database }, `advisory database is stale (${database.ageDays.toFixed(1)} days)`);
  }
  const out = collector();
  const err = collector();
  const args = metadataPath ? checkArgs({ config, metadata: metadataPath }) : checkArgs({ config, manifest: join(root, "Cargo.toml") });
  const record = { ...await runToolImpl(tool, binary, args, { stdout: out.stream, stderr: err.stream, cwd: root, env: tokenFreeEnvironment() }),
    prepareSeconds: prepared.seconds, database };
  const parsed = parseOutput(err.text());
  // Plain text never reaches the log unprefixed, so it cannot start a workflow command.
  prefixLines(parsed.plain.join("\n"), "cargo-deny: ", write);
  if (record.execution !== "completed") return { ...record, coverage: "unknown" };
  if (!parsed.summary) return failure(record, "cargo-deny wrote no summary");
  const logErrors = parsed.logs.filter((log) => log.level === "ERROR");
  if (logErrors.length) return failure(record, `cargo-deny logged ${logErrors.length} errors`);
  // The exit code and the summary must agree; otherwise the result is not trusted.
  if (expectedExitCode(parsed.summary) !== record.exitCode) {
    return failure(record, `cargo-deny exit code ${record.exitCode} does not match the summary (${expectedExitCode(parsed.summary)})`);
  }
  if (!metadataPath && sha256(lock) !== lockBefore) return failure(record, "Cargo.lock changed during the check");
  const findings = parsed.diagnostics.filter((diagnostic) => diagnostic.severity === "error").map(normalize);
  const warnings = parsed.diagnostics.filter((diagnostic) => diagnostic.severity === "warning");
  annotations(findings).forEach(write);
  const count = (items, key) => Object.fromEntries([...new Set(items.map(key))].sort().map((value) => [value, items.filter((item) => key(item) === value).length]));
  // Without the crates.io index the yanked check cannot run for every crate: coverage is partial.
  const indexFailures = warnings.filter((warning) => warning.code === "index-failure").length;
  return {
    ...record,
    coverage: indexFailures ? "partial" : "complete",
    findingCount: findings.length,
    codes: count(findings, (finding) => finding.code),
    warnings: count(warnings, (warning) => warning.code ?? "unknown"),
    checks: Object.fromEntries(Object.keys(CHECK_BITS).map((check) => [check, { errors: parsed.summary[check]?.errors ?? 0,
      warnings: parsed.summary[check]?.warnings ?? 0 }])),
    results: findings.map(({ code, id, crate, version }) => ({ code, id, crate, version })),
    lockUnchanged: metadataPath ? null : true,
  };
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
    return results;
  } finally { rmSync(directory, { recursive: true, force: true }); }
}

const loadPolicy = (path = process.env.AKRA_CI_QUALITY_POLICY || DEFAULT_POLICY) => validatePolicy(JSON.parse(readFileSync(path, "utf8")));

export async function main(args) {
  const [command, ...rest] = args;
  const policy = loadPolicy();
  const tool = findTool(policy);
  if (command === "install") {
    if (!rest[0]) throw new Error("usage: install <directory>");
    console.log(await install(policy, rest[0]) ? "installed cargo-deny" : "cargo-deny is disabled; nothing installed");
  } else if (command === "self-test") {
    if (!rest[0]) throw new Error("usage: self-test <bin-directory>");
    console.log(JSON.stringify(await selfTest(policy, join(resolve(rest[0]), "cargo-deny"))));
  } else if (command === "scan") {
    const [binDirectory, root] = rest;
    if (!binDirectory || !root) throw new Error("usage: scan <bin-directory> <source-root>");
    if (tool.mode === "disabled") { console.log("cargo-deny is disabled in the trusted policy"); return; }
    const scanned = execFileSync("git", ["-C", root, "rev-parse", "HEAD"], { encoding: "utf8" }).trim();
    const record = { ...await scan(policy, resolve(root), join(resolve(binDirectory), "cargo-deny")), policyDigest: policyDigest(policy),
      commit: scanned, runId: process.env.GITHUB_RUN_ID, attempt: process.env.GITHUB_RUN_ATTEMPT };
    const results = process.env.AKRA_CI_QUALITY_RESULTS || "artifacts/ci-quality";
    mkdirSync(results, { recursive: true });
    appendFileSync(join(results, "runs.jsonl"), JSON.stringify(record) + "\n");
    const codes = Object.entries(record.codes ?? {}).map(([code, n]) => `${code} ${n}`).join(", ") || "none";
    const checks = Object.entries(record.checks ?? {}).map(([check, n]) => `${check} ${n.errors}/${n.warnings}`).join(", ") || "none";
    const summary = [`### cargo-deny ${tool.version} (${tool.mode})`, "",
      `- execution: ${record.execution}, findings: ${record.findings} (${record.findingCount ?? 0}: ${codes})${record.error ? `, error: ${record.error}` : ""}`,
      `- checks (errors/warnings): ${checks}`,
      `- coverage: ${record.coverage}; advisory database ${record.database?.revision?.slice(0, 12) ?? "none"} (${record.database ? `${record.database.ageDays.toFixed(1)} days old` : "missing"})`,
      `- time: prepare ${(record.prepareSeconds ?? 0).toFixed(1)} s, check ${(record.seconds ?? 0).toFixed(1)} s`, ""].join("\n");
    console.log(summary);
    if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, summary + "\n");
    // Advisory: findings never fail the step. A tool failure does.
    process.exitCode = record.execution === "completed" ? (tool.mode === "enforced" && record.findings === "present" ? 1 : 0) : 1;
  } else {
    throw new Error("usage: ci-quality-cargo-deny.mjs <install|self-test|scan>");
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await main(process.argv.slice(2));
}
