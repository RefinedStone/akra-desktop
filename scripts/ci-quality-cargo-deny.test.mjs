import assert from "node:assert/strict";
import { test } from "node:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CHECK_BITS, TRUSTED_CONFIG, annotations, checkArgs, expectedExitCode, fixtureMetadata, install, parseOutput, scan,
  tokenFreeEnvironment } from "./ci-quality-cargo-deny.mjs";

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

test("a disabled cargo-deny installs nothing", async () => {
  const disabled = { ...policy, tools: policy.tools.map((tool) => tool.id === "cargo-deny" ? { ...tool, mode: "disabled" } : tool) };
  assert.equal(await install(disabled, "/nonexistent", { fetchImpl: () => { throw new Error("no download expected"); } }), null);
});

test("install checks the archive digest and moves the binary out of the release folder", async () => {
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
