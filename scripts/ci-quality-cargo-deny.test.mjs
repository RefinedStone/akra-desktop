import assert from "node:assert/strict";
import { test } from "node:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CHECK_BITS, TRUSTED_CONFIG, annotations, cargoEnvironment, checkArgs, contractProblem, expectedExitCode, fixtureMetadata,
  benchmarkDatabaseRevision, databaseState, install, parseOutput, pinDatabaseRevision, prepare, prepareCargoHome, scan,
  tokenFreeEnvironment, trustedToolchain, untrustedCargoConfig, selfTest } from "./ci-quality-cargo-deny.mjs";
import { fixedSystemGit, observe } from "./ci-quality-bench.mjs";

const policy = JSON.parse(readFileSync(new URL("./ci-quality-policy.json", import.meta.url), "utf8"));
const cargoDeny = policy.tools.find((tool) => tool.id === "cargo-deny");

const withLock = () => {
  const root = mkdtempSync(join(tmpdir(), "akra-cargo-deny-test-"));
  writeFileSync(join(root, "Cargo.lock"), "version = 4\n");
  return root;
};
const line = (type, fields) => JSON.stringify({ type, fields });
const summary = (errors = {}) => line("summary", Object.fromEntries(Object.keys(CHECK_BITS)
  .map((check) => [check, { errors: errors[check] ?? 0, warnings: 0, notes: 0, helps: 0 }])));
const vulnerability = line("diagnostic", { severity: "error", code: "vulnerability", message: "m",
  advisory: { id: "RUSTSEC-2019-0009", package: "smallvec", title: "Double-free", description: "long secret-free description" },
  graphs: [{ Krate: { name: "smallvec", version: "0.6.9" } }] });
// A fake runTool writes the given JSON lines to stderr, like cargo-deny does.
const fakeRun = (stderr, record = {}) => async (tool, command, args, options) => {
  options.stderr.write(stderr);
  return { tool: tool.id, execution: "completed", findings: "present", coverage: "unverified", publish: "not-attempted",
    exitCode: 1, seconds: 0.1, args, options, ...record };
};
const fresh = () => ({ revision: "a".repeat(40), date: "2026-12-03T00:00:00Z", ageDays: 0.5 });
const options = (stderr, record, extra = {}) => ({ runToolImpl: fakeRun(stderr, record), prepareImpl: () => ({ ok: true, seconds: 1 }),
  databaseImpl: fresh, write: () => {}, ...extra });

test("the policy pins cargo-deny by checksum, keeps it advisory and maps every check bit to findings", () => {
  assert.equal(cargoDeny.mode, "advisory");
  assert.match(cargoDeny.pin, /^sha256:[0-9a-f]{64}$/);
  assert.match(cargoDeny.download, new RegExp(`/${cargoDeny.version}/cargo-deny-${cargoDeny.version}-x86_64-unknown-linux-musl\\.tar\\.gz$`));
  assert.deepEqual(cargoDeny.exitCodes, { clean: [0], findings: Array.from({ length: 15 }, (_, index) => index + 1) });
});

test("the check keeps the locked graph, runs offline with the trusted config and covers all four checks", () => {
  const args = checkArgs({ config: TRUSTED_CONFIG, manifest: "/src/Cargo.toml" });
  for (const flag of ["--locked", "--offline"]) assert.ok(args.includes(flag), flag);
  assert.equal(args[args.indexOf("--config") + 1], TRUSTED_CONFIG);
  assert.deepEqual(args.slice(args.indexOf("check") + 1), ["advisories", "bans", "licenses", "sources"]);
  assert.ok(TRUSTED_CONFIG.endsWith("deny.toml"));
});

test("the tool environment has no token", () => {
  assert.deepEqual(tokenFreeEnvironment({ PATH: "/bin", GITHUB_TOKEN: "x", GH_TOKEN: "y", CARGO_REGISTRY_TOKEN: "z" }), { PATH: "/bin" });
});

test("the summary sets one exit code bit for each check with errors", () => {
  const parsed = parseOutput([vulnerability, "plain text", summary({ advisories: 1, sources: 2 })].join("\n"));
  assert.equal(parsed.diagnostics.length, 1);
  assert.deepEqual(parsed.plain, ["plain text"]);
  assert.equal(expectedExitCode(parsed.summary), 9);
  assert.equal(expectedExitCode(parseOutput(summary()).summary), 0);
});

test("findings become warning annotations with ID and crate, without the advisory description", () => {
  const [annotation] = annotations([{ code: "vulnerability", id: "RUSTSEC-2019-0009", crate: "smallvec", message: "Double-free" }]);
  assert.match(annotation, /^::warning file=Cargo.lock,line=1,col=1,title=cargo-deny vulnerability RUSTSEC-2019-0009 \(smallvec\)::Double-free$/);
});

test("a disabled cargo-deny installs and self-tests nothing", async () => {
  const disabled = { ...policy, tools: policy.tools.map((tool) => tool.id === "cargo-deny" ? { ...tool, mode: "disabled" } : tool) };
  assert.equal(await install(disabled, "/nonexistent", { fetchImpl: () => { throw new Error("no download expected"); } }), null);
  assert.equal(await selfTest(disabled, "/nonexistent"), null);
});

// The pinned build is for Linux runners, and GNU tar in Git Bash reads `C:` as a remote host.
test("install checks the archive digest and moves the binary out of the release folder", { skip: process.platform === "win32" }, async () => {
  const work = mkdtempSync(join(tmpdir(), "akra-cargo-deny-install-"));
  try {
    const folder = `cargo-deny-${cargoDeny.version}-x86_64-unknown-linux-musl`;
    mkdirSync(join(work, "pack", folder), { recursive: true });
    writeFileSync(join(work, "pack", folder, "cargo-deny"), "#!/bin/sh\n");
    execFileSync("tar", ["-czf", join(work, "a.tar.gz"), "-C", join(work, "pack"), folder]);
    const bytes = readFileSync(join(work, "a.tar.gz"));
    const pinned = { ...policy, tools: policy.tools.map((tool) => tool.id === "cargo-deny"
      ? { ...tool, pin: `sha256:${createHash("sha256").update(bytes).digest("hex")}` } : tool) };
    const fetchImpl = async () => ({ ok: true, arrayBuffer: async () => bytes });
    const path = await install(pinned, join(work, "bin"), { fetchImpl });
    assert.equal(path, join(work, "bin", "cargo-deny"));
    assert.ok(!existsSync(join(work, "bin", folder)));
    await assert.rejects(install(policy, join(work, "other"), { fetchImpl }), /checksum mismatch/);
  } finally { rmSync(work, { recursive: true, force: true }); }
});

test("scan records findings, check counts and the database revision, and prefixes plain stderr", async () => {
  const root = withLock();
  try {
    const lines = [];
    const stderr = [vulnerability, "::add-mask::x", line("diagnostic", { severity: "warning", code: "duplicate" }), summary({ advisories: 1 })].join("\n");
    const record = await scan(policy, root, "cargo-deny", options(stderr, {}, { write: (text) => lines.push(text) }));
    assert.equal(record.execution, "completed");
    assert.equal(record.coverage, "complete");
    assert.equal(record.findingCount, 1);
    assert.deepEqual(record.codes, { vulnerability: 1 });
    assert.deepEqual(record.warnings, { duplicate: 1 });
    assert.deepEqual(record.results, [{ code: "vulnerability", id: "RUSTSEC-2019-0009", crate: "smallvec", version: "0.6.9" }]);
    assert.equal(record.database.revision, "a".repeat(40));
    assert.equal(record.lockUnchanged, true);
    assert.equal(record.options.env.GITHUB_TOKEN, undefined);
    assert.ok(!JSON.stringify(record).includes("description"));
    assert.ok(lines.every((text) => !text.startsWith("::add-mask")));
    assert.ok(lines.includes("cargo-deny: ::add-mask::x"));
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("a missing index for the yanked check makes coverage partial", async () => {
  const root = withLock();
  try {
    const stderr = [line("diagnostic", { severity: "warning", code: "index-failure" }), summary()].join("\n");
    const record = await scan(policy, root, "cargo-deny", options(stderr, { findings: "none", exitCode: 0 }));
    assert.equal(record.execution, "completed");
    assert.equal(record.coverage, "partial");
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("a stale, missing or unfetched advisory database is a failure and the check does not start", async () => {
  const root = withLock();
  try {
    let started = 0;
    const runToolImpl = async () => { started += 1; };
    const stale = await scan(policy, root, "cargo-deny", { ...options(""), runToolImpl, databaseImpl: () => ({ ...fresh(), ageDays: 8 }) });
    assert.equal(stale.execution, "failed");
    assert.match(stale.error, /stale/);
    const missing = await scan(policy, root, "cargo-deny", { ...options(""), runToolImpl, databaseImpl: () => null });
    assert.equal(missing.error, "no advisory database");
    const unfetched = await scan(policy, root, "cargo-deny", { ...options(""), runToolImpl,
      prepareImpl: () => ({ ok: false, seconds: 2, error: "advisory database fetch failed" }) });
    assert.equal(unfetched.execution, "failed");
    assert.equal(started, 0);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("disagreeing exit code, missing summary, logged errors, a changed lock or no lock are failures", async () => {
  const root = withLock();
  const empty = mkdtempSync(join(tmpdir(), "akra-cargo-deny-empty-"));
  try {
    const mismatch = await scan(policy, root, "cargo-deny", options([vulnerability, summary({ advisories: 1 })].join("\n"), { exitCode: 3 }));
    assert.equal(mismatch.execution, "failed");
    assert.equal(mismatch.findings, "unknown");
    const noSummary = await scan(policy, root, "cargo-deny", options(vulnerability));
    assert.equal(noSummary.error, "cargo-deny wrote no summary");
    const logged = await scan(policy, root, "cargo-deny", options([line("log", { level: "ERROR", message: "failed" }), summary({ advisories: 1 })].join("\n")));
    assert.equal(logged.execution, "failed");
    const changing = async (tool, command, args, toolOptions) => {
      writeFileSync(join(root, "Cargo.lock"), "version = 4\n# changed\n");
      return fakeRun(summary(), { findings: "none", exitCode: 0 })(tool, command, args, toolOptions);
    };
    const changed = await scan(policy, root, "cargo-deny", { ...options(""), runToolImpl: changing });
    assert.equal(changed.error, "Cargo.lock changed during the check");
    const noLock = await scan(policy, empty, "cargo-deny", options(summary()));
    assert.equal(noLock.error, "no Cargo.lock to check");
    const failed = await scan(policy, root, "cargo-deny", options("", { execution: "failed", findings: "unknown" }));
    assert.equal(failed.coverage, "unknown");
  } finally {
    rmSync(root, { recursive: true, force: true });
    rmSync(empty, { recursive: true, force: true });
  }
});

test("the self-test fixture graph has the known-vulnerable, GPL, git and duplicate crates only in the positive case", () => {
  const positive = fixtureMetadata("/fixture", true);
  const names = positive.packages.map((pkg) => `${pkg.name}@${pkg.version}`);
  assert.deepEqual(names, ["fixture@0.1.0", "smallvec@0.6.9", "gplcrate@1.0.0", "gitdep@0.1.0", "dupe@1.0.0", "dupe@2.0.0"]);
  assert.ok(positive.packages.find((pkg) => pkg.name === "gitdep").source.startsWith("git+https://example.invalid/"));
  assert.equal(positive.resolve.nodes[0].deps.length, 5);
  assert.deepEqual(fixtureMetadata("/fixture", false).packages.map((pkg) => pkg.name), ["fixture"]);
});

test("Cargo runs with the trusted toolchain, a harness-owned CARGO_HOME and no inherited Cargo variables", () => {
  assert.equal(trustedToolchain(), "1.95.0");
  const work = mkdtempSync(join(tmpdir(), "akra-cargo-deny-toolchain-"));
  try {
    writeFileSync(join(work, "rust-toolchain.toml"), "[toolchain]\nprofile = \"minimal\"\n");
    assert.throws(() => trustedToolchain(join(work, "rust-toolchain.toml")), /no toolchain channel/);
  } finally { rmSync(work, { recursive: true, force: true }); }
  const environment = cargoEnvironment({ toolchain: "1.95.0", cargoHome: "/trusted/home", environment: {
    PATH: "/bin", RUSTUP_HOME: "/r", RUSTUP_TOOLCHAIN: "nightly", CARGO_HOME: "/pr", CARGO_REGISTRIES_X_INDEX: "https://evil.invalid",
    CARGO_NET_OFFLINE: "false", CARGO: "/evil/cargo", RUSTC_WRAPPER: "/evil", RUSTFLAGS: "-C x", GITHUB_TOKEN: "t" } });
  assert.deepEqual(environment, { PATH: "/bin", RUSTUP_HOME: "/r", RUSTUP_TOOLCHAIN: "1.95.0", CARGO_HOME: "/trusted/home", CARGO_TERM_COLOR: "never" });
});

test("toolchain parsing stays on one line and handles CRLF and long whitespace", () => {
  const root = mkdtempSync(join(tmpdir(), "akra-cargo-deny-toolchain-lines-"));
  try {
    const path = join(root, "rust-toolchain.toml");
    writeFileSync(path, "[toolchain]\r\n\t channel \t=\t \"1.95.0\" # comment\r\n");
    assert.equal(trustedToolchain(path), "1.95.0");
    writeFileSync(path, "[toolchain]\nchannel\n=\n\"nightly\"\n" + " \t\n".repeat(16000) + "channel = \"1.95.0\"\n");
    assert.equal(trustedToolchain(path), "1.95.0");
    writeFileSync(path, " ".repeat(160000) + "\nchannel = \"unterminated\n");
    assert.throws(() => trustedToolchain(path), /no toolchain channel/);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("a Cargo config in the scanned tree is refused before Cargo runs; a rust-toolchain file is overridden", async () => {
  const root = withLock();
  const cargoHome = mkdtempSync(join(tmpdir(), "akra-cargo-deny-home-"));
  try {
    const seen = [];
    const prepareImpl = (binary, tree, config, { env }) => { seen.push(env); return { ok: true, seconds: 1 }; };
    writeFileSync(join(root, "rust-toolchain.toml"), "[toolchain]\nchannel = \"nightly\"\n");
    const record = await scan(policy, root, "cargo-deny", options(summary(), { findings: "none", exitCode: 0 }, { prepareImpl, cargoHome }));
    assert.equal(record.execution, "completed");
    assert.equal(seen[0].RUSTUP_TOOLCHAIN, "1.95.0");
    assert.equal(seen[0].CARGO_HOME, cargoHome);
    assert.equal(record.options.env.RUSTUP_TOOLCHAIN, "1.95.0");
    assert.equal(record.toolchain, "1.95.0");
    for (const name of ["config", "config.toml"]) {
      mkdirSync(join(root, ".cargo"), { recursive: true });
      writeFileSync(join(root, ".cargo", name), "[net]\noffline = false\n");
      assert.deepEqual(untrustedCargoConfig(root), [`.cargo/${name}`]);
      const refused = await scan(policy, root, "cargo-deny", options(summary(), {}, { prepareImpl, cargoHome }));
      assert.equal(refused.execution, "failed");
      assert.match(refused.error, /refused/);
      rmSync(join(root, ".cargo"), { recursive: true });
    }
    assert.equal(seen.length, 1);
  } finally {
    rmSync(root, { recursive: true, force: true });
    rmSync(cargoHome, { recursive: true, force: true });
  }
});

test("the harness CARGO_HOME drops config and credential files and reports what was cached", () => {
  const cargoHome = mkdtempSync(join(tmpdir(), "akra-cargo-deny-home-"));
  try {
    assert.deepEqual(prepareCargoHome(cargoHome), { registryCached: false, databaseCached: false });
    writeFileSync(join(cargoHome, "config.toml"), "[source.crates-io]\n");
    writeFileSync(join(cargoHome, "credentials.toml"), "token = \"x\"\n");
    mkdirSync(join(cargoHome, "registry", "cache", "index"), { recursive: true });
    mkdirSync(join(cargoHome, "advisory-dbs", "advisory-db-1"), { recursive: true });
    assert.deepEqual(prepareCargoHome(cargoHome), { registryCached: true, databaseCached: true });
    assert.ok(!existsSync(join(cargoHome, "config.toml")));
    assert.ok(!existsSync(join(cargoHome, "credentials.toml")));
  } finally { rmSync(cargoHome, { recursive: true, force: true }); }
});

test("a malformed summary or diagnostics that do not add up to it are not trusted", () => {
  const parsed = (lines) => parseOutput(lines.join("\n"));
  assert.equal(contractProblem(parsed([vulnerability, summary({ advisories: 1 })]), 1), null);
  assert.match(contractProblem(parsed([line("summary", { advisories: { errors: 0, warnings: 0 } })]), 0), /no numeric counts for bans, licenses, sources/);
  const text = line("summary", { ...Object.fromEntries(Object.keys(CHECK_BITS).map((check) => [check, { errors: 0, warnings: 0 }])),
    licenses: { errors: "0", warnings: 0 } });
  assert.match(contractProblem(parsed([text]), 0), /licenses/);
  assert.match(contractProblem(parsed([summary({ advisories: 1 })]), 1), /0 error diagnostics but the summary has 1/);
  assert.match(contractProblem(parsed([vulnerability, vulnerability, summary({ advisories: 1 })]), 1), /2 error diagnostics/);
  assert.match(contractProblem(parsed([vulnerability]), 1), /no summary/);
});

test("the record keeps check, preparation and end-to-end time apart, and the benchmark budget uses end-to-end", async () => {
  const root = withLock();
  try {
    const record = await scan(policy, root, "cargo-deny", options(summary(), { findings: "none", exitCode: 0, seconds: 0.5 },
      { prepareImpl: () => ({ ok: true, seconds: 20 }), installSeconds: 3 }));
    assert.equal(record.seconds, 0.5);
    assert.equal(record.prepareSeconds, 20);
    assert.equal(record.installSeconds, 3);
    assert.ok(record.totalSeconds >= 3 && record.totalSeconds < 10, "total uses the real elapsed time plus install");
    const refused = await scan(policy, root, "cargo-deny", options("", {}, { prepareImpl: () => ({ ok: false, seconds: 2, error: "x" }), installSeconds: 1 }));
    assert.ok(refused.totalSeconds >= 1);
    const request = { pairId: "p1", mode: "B", scenario: "dependencies", cacheCohort: "cold", order: "AB", tool: "cargo-deny",
      sourceSha: "a".repeat(40), baseSha: "b".repeat(40), cacheNamespace: "n" };
    const records = [{ ...record, totalSeconds: 24, policyDigest: (await import("./ci-quality-bench.mjs")).policyDigest(policy) }];
    const observation = observe(policy, request, { records, sourceTree: "c".repeat(40), environment: { BENCH_CANDIDATE_START_MS: "1000", BENCH_CANDIDATE_END_MS: "26000" } });
    assert.deepEqual(observation.metrics, { seconds: 25, scanSeconds: 0.5, prepareSeconds: 24.5 });
    assert.deepEqual(observation.runs[0].cache, record.cache);
    assert.equal(observation.runs[0].totalSeconds, 24);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("preparation installs the trusted toolchain, then fetches crates and the database with the trusted environment", () => {
  const calls = [];
  const spawn = (command, args, options) => {
    calls.push(command === "rustup" ? [command, ...args, options.cwd === "/src"] : [command, ...args, options.env.RUSTUP_TOOLCHAIN, options.cwd]);
    return { status: 0 };
  };
  const env = cargoEnvironment({ toolchain: "1.95.0", cargoHome: "/home", environment: { PATH: "/bin" } });
  assert.equal(prepare("/bin/cargo-deny", "/src", "/trusted/deny.toml", { env, spawn }).ok, true);
  // rustup never runs inside the scanned tree.
  assert.deepEqual(calls, [["rustup", "toolchain", "install", "1.95.0", "--profile", "minimal", false],
    ["cargo", "fetch", "--locked", "1.95.0", "/src"],
    ["/bin/cargo-deny", "--locked", "--config", "/trusted/deny.toml", "fetch", "db", "1.95.0", "/src"]]);
  const failing = (command) => ({ status: command === "cargo" ? 101 : 0 });
  assert.equal(prepare("/bin/cargo-deny", "/src", "/c", { env, spawn: failing }).error, "cargo fetch --locked failed");
});

const withSnapshot = (revision = "a".repeat(40)) => ({ ...policy, experiment: {
  ...policy.experiment, cargoDenySnapshot: { advisoryRevision: revision, registryIdentity: null },
} });

test("a benchmark pin is a full trusted commit and invalid pins start neither preparation nor scan", async () => {
  const pin = "a".repeat(40);
  assert.equal(benchmarkDatabaseRevision(withSnapshot(pin), undefined), undefined);
  assert.equal(benchmarkDatabaseRevision(withSnapshot(pin), pin), pin);
  for (const invalid of ["main", "a".repeat(39), "A".repeat(40), "b".repeat(40), null, pin + "\n"]) {
    assert.throws(() => benchmarkDatabaseRevision(withSnapshot(pin), invalid), /trusted policy/);
  }
  const root = withLock();
  const cargoHome = mkdtempSync(join(tmpdir(), "akra-cargo-deny-pin-"));
  try {
    let calls = 0;
    const record = await scan(withSnapshot(pin), root, "cargo-deny", options("", {}, {
      cargoHome, expectedDatabaseRevision: "main",
      prepareImpl: () => { calls++; }, runToolImpl: async () => { calls++; },
    }));
    assert.equal(record.execution, "failed");
    assert.equal(calls, 0);
  } finally { rmSync(root, { recursive: true, force: true }); rmSync(cargoHome, { recursive: true, force: true }); }
});

test("benchmark preparation selects the pin after the normal toolchain, crate and database fetches", () => {
  const cargoHome = mkdtempSync(join(tmpdir(), "akra-cargo-deny-pin-"));
  const pin = "a".repeat(40);
  const directory = join(cargoHome, "advisory-dbs", "advisory-db-fixture");
  mkdirSync(join(directory, ".git"), { recursive: true });
  try {
    const calls = [];
    const env = cargoEnvironment({ toolchain: "1.95.0", cargoHome, environment: { PATH: process.env.PATH } });
    const spawn = (command, args, options) => {
      calls.push({ command, args, options });
      return { status: 0, stdout: args.includes("--show-toplevel") ? directory + "\n"
        : args.includes("rev-parse") ? pin + "\n" : "" };
    };
    const result = prepare("cargo-deny", "/source", "/trusted/deny.toml", { env, spawn, expectedDatabaseRevision: pin });
    assert.equal(result.ok, true);
    assert.deepEqual(calls.slice(0, 3).map(c => c.command), ["rustup", "cargo", "cargo-deny"]);
    assert.ok(calls.slice(3).every(c => c.command === fixedSystemGit() && c.args[c.args.indexOf("-C") + 1] === directory));
    assert.ok(calls.some(c => c.args.slice(-3).join(" ") === "checkout --detach " + pin));
    assert.ok(calls.every(c => !c.args.includes("--force")));
    assert.equal(calls.find(c => c.command === fixedSystemGit()).options.env.GIT_CONFIG_NOSYSTEM, "1");
    const invalidCalls = [];
    assert.equal(prepare("cargo-deny", "/source", "/config", { env,
      expectedDatabaseRevision: "short", spawn: (...args) => invalidCalls.push(args) }).ok, false);
    assert.equal(invalidCalls.length, 0);
  } finally { rmSync(cargoHome, { recursive: true, force: true }); }
});

test("the fixed Git installation ignores child PATH and refuses a dirty clone without discarding files", () => {
  const cargoHome = mkdtempSync(join(tmpdir(), "akra-cargo-deny-pin-git-"));
  const directory = join(cargoHome, "advisory-dbs", "advisory-db-fixture");
  mkdirSync(directory, { recursive: true });
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.toUpperCase().startsWith("GIT_")));
  Object.assign(env, { GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: join(cargoHome, "no-global-config"), GIT_TERMINAL_PROMPT: "0" });
  const git = (...args) => execFileSync(fixedSystemGit(), ["-c", "core.hooksPath=" + join(cargoHome, "no-hooks"),
    "-c", "commit.gpgsign=false", "-c", "user.name=Benchmark Fixture", "-c", "user.email=fixture@example.invalid",
    "-C", directory, ...args], { env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
  try {
    git("init", "--quiet");
    writeFileSync(join(directory, "advisory.txt"), "pinned\n");
    git("add", "advisory.txt"); git("commit", "--quiet", "-m", "pinned");
    const pin = git("rev-parse", "HEAD");
    writeFileSync(join(directory, "advisory.txt"), "latest\n");
    git("add", "advisory.txt"); git("commit", "--quiet", "-m", "latest");
    assert.notEqual(git("rev-parse", "HEAD"), pin);
    const noPath = Object.fromEntries(Object.entries(env).filter(([name]) => name.toUpperCase() !== "PATH"));
    Object.assign(noPath, { PATH: join(cargoHome, "no-executables"), GIT_DIR: "/unrelated", GH_TOKEN: "fixture-secret" });
    assert.deepEqual(pinDatabaseRevision(cargoHome, pin, { environment: noPath }), { ok: true });
    assert.equal(readFileSync(join(directory, "advisory.txt"), "utf8"), "pinned\n");
    const state = databaseState({ cargoHome, verifyClean: true });
    assert.equal(state.revision, pin); assert.equal(state.clean, true);
    writeFileSync(join(directory, "advisory.txt"), "operator change\n");
    assert.equal(pinDatabaseRevision(cargoHome, pin, { environment: env }).ok, false);
    assert.equal(readFileSync(join(directory, "advisory.txt"), "utf8"), "operator change\n");
    writeFileSync(join(directory, "advisory.txt"), "pinned\n");
    assert.equal(git("status", "--porcelain", "--untracked-files=all"), "");
    const outside = join(cargoHome, "outside-worktree");
    mkdirSync(outside); writeFileSync(join(outside, "advisory.txt"), "pinned\n");
    git("config", "core.worktree", outside);
    assert.equal(git("status", "--porcelain", "--untracked-files=all"), "");
    assert.deepEqual(pinDatabaseRevision(cargoHome, pin, { environment: env }),
      { ok: false, error: "benchmark advisory worktree is outside the owned clone" });
    assert.equal(readFileSync(join(outside, "advisory.txt"), "utf8"), "pinned\n");
  } finally { rmSync(cargoHome, { recursive: true, force: true }); }
});

test("a pinned scan verifies both database observations and keeps the registry identity unknown", async () => {
  const root = withLock();
  const cargoHome = mkdtempSync(join(tmpdir(), "akra-cargo-deny-pin-"));
  const pin = "a".repeat(40);
  try {
    const seen = [];
    let observations = 0;
    const record = await scan(withSnapshot(pin), root, "cargo-deny", options(summary(), { findings: "none", exitCode: 0 }, {
      cargoHome, expectedDatabaseRevision: pin,
      prepareImpl: (binary, source, config, extra) => { seen.push(extra); return { ok: true, seconds: 1 }; },
      databaseImpl: (extra) => { observations++; assert.equal(extra.verifyClean, true); return { ...fresh(), clean: true }; },
    }));
    assert.equal(seen[0].expectedDatabaseRevision, pin);
    assert.equal(observations, 2);
    assert.equal(record.execution, "completed");
    assert.equal(record.database.expectedRevision, pin);
    assert.equal(record.database.unchanged, true);
    assert.equal(record.database.registryIdentity, null);
    assert.equal(record.database.revision, pin);
  } finally { rmSync(root, { recursive: true, force: true }); rmSync(cargoHome, { recursive: true, force: true }); }
});

test("pinned scans reject stale, unknown, dirty and drifting database snapshots while preserving cancellation", async () => {
  const root = withLock();
  const cargoHome = mkdtempSync(join(tmpdir(), "akra-cargo-deny-pin-"));
  const pin = "a".repeat(40);
  try {
    const good = { ...fresh(), clean: true };
    for (const before of [null, { ...good, revision: "b".repeat(40) }, { ...good, clean: false },
      { ...good, ageDays: 8 }, { ...good, ageDays: -1 }, { ...good, ageDays: undefined }]) {
      let scans = 0;
      const record = await scan(withSnapshot(pin), root, "cargo-deny", options("", {}, {
        cargoHome, expectedDatabaseRevision: pin, databaseImpl: () => before,
        runToolImpl: async () => { scans++; },
      }));
      assert.equal(record.execution, "failed"); assert.equal(scans, 0);
    }
    for (const after of [null, { ...good, revision: "b".repeat(40) }, { ...good, clean: false },
      { ...good, date: "2026-12-04T00:00:00Z" }, { ...good, ageDays: 8 }]) {
      let reads = 0;
      const record = await scan(withSnapshot(pin), root, "cargo-deny", options(summary(), { findings: "none", exitCode: 0 }, {
        cargoHome, expectedDatabaseRevision: pin, databaseImpl: () => ++reads === 1 ? good : after,
      }));
      assert.equal(record.execution, "failed"); assert.equal(record.database.unchanged, false);
      assert.match(record.error, /changed during/);
    }
    let reads = 0;
    const cancelled = await scan(withSnapshot(pin), root, "cargo-deny", options("", { execution: "cancelled", findings: "unknown" }, {
      cargoHome, expectedDatabaseRevision: pin, databaseImpl: () => ++reads === 1 ? good : null,
    }));
    assert.equal(cancelled.execution, "cancelled");
    assert.equal(cancelled.coverage, "unknown");
  } finally { rmSync(root, { recursive: true, force: true }); rmSync(cargoHome, { recursive: true, force: true }); }
});
