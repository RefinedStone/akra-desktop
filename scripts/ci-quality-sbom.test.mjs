import assert from "node:assert/strict";
import { test } from "node:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SCOPES, SYFT_CONFIG, cargoLockPackages, coverage, install, leakedPaths, normalize, npmLockPackages, regularFile, scan,
  scopeMap, summaryMarkdown, syftEnvironment } from "./ci-quality-sbom.mjs";

const policy = JSON.parse(readFileSync(new URL("./ci-quality-policy.json", import.meta.url), "utf8"));
const sbom = policy.tools.find((tool) => tool.id === "sbom");

const CARGO = [
  "[[package]]", 'name = "app"', 'version = "0.1.0"', "",
  "[[package]]", 'name = "serde"', 'version = "1.0.0"', 'source = "registry+https://github.com/rust-lang/crates.io-index"', "",
  "[[package]]", 'name = "gitdep"', 'version = "0.2.0"', 'source = "git+https://example.invalid/gitdep#abc"', "",
].join("\n");
const NPM = JSON.stringify({ lockfileVersion: 3, packages: {
  "": { name: "root", version: "1.0.0" },
  "node_modules/a": { version: "1.0.0" },
  "node_modules/b": { version: "2.0.0", dev: true },
  "node_modules/c": { version: "3.0.0", optional: true },
  "node_modules/b/node_modules/a": { version: "1.0.0", dev: true },
  "node_modules/local": { resolved: "../local", link: true },
} });
const component = (ecosystem, name, version, extra = {}) => ({ type: "library", name, version,
  purl: `pkg:${ecosystem}/${name}@${version}`, "bom-ref": `${name}-${version}`, ...extra });
const bom = (components) => ({ bomFormat: "CycloneDX", specVersion: "1.6", serialNumber: "urn:uuid:x",
  metadata: { timestamp: "2026-12-03T00:00:00Z", tools: { components: [{ name: "syft" }] }, component: { name: "/tmp/akra-sbom-x/desktop" } },
  components });

test("the policy pins Syft by checksum, keeps it advisory and maps only exit 0 as completed", () => {
  assert.equal(sbom.mode, "advisory");
  assert.match(sbom.pin, /^sha256:[0-9a-f]{64}$/);
  assert.match(sbom.download, new RegExp(`/v${sbom.version}/syft_${sbom.version}_linux_amd64\\.tar\\.gz$`));
  assert.deepEqual(sbom.exitCodes, { clean: [0], findings: [] });
});

test("the trusted Syft config makes no network calls and keeps dev entries for lockfile coverage", () => {
  assert.match(SYFT_CONFIG, /check-for-app-update: false/);
  assert.equal((SYFT_CONFIG.match(/search-remote-licenses: false/g) ?? []).length, 3);
  assert.match(SYFT_CONFIG, /include-dev-dependencies: true/);
  assert.deepEqual(SCOPES.map((scope) => scope.lockfile), ["Cargo.lock", "desktop/package-lock.json", "package-lock.json"]);
});

test("the Syft environment drops overrides and tokens and points config lookups at an empty home", () => {
  const environment = syftEnvironment("/w/home", { PATH: "/bin", SYFT_CONFIG: "/evil.yaml", SYFT_JAVASCRIPT_SEARCH_REMOTE_LICENSES: "true",
    GITHUB_TOKEN: "x", GH_TOKEN: "y", HOME: "/Users/me" });
  assert.deepEqual(environment, { PATH: "/bin", HOME: "/w/home", XDG_CONFIG_HOME: "/w/home/.config", SYFT_CHECK_FOR_APP_UPDATE: "false" });
});

test("Cargo.lock components are registry and git packages, never workspace members", () => {
  assert.deepEqual(cargoLockPackages(CARGO).map(({ name, version }) => `${name}@${version}`), ["serde@1.0.0", "gitdep@0.2.0"]);
  assert.throws(() => cargoLockPackages("[[package]]\nversion = \"1\"\n"), /without name/);
});

test("npm lockfile entries keep dev and optional scope; links and v1 lockfiles are handled", () => {
  const packages = npmLockPackages(NPM);
  assert.equal(packages.length, 4);
  const scopes = scopeMap(packages);
  assert.deepEqual(Object.fromEntries(scopes), { "a@1.0.0": "required", "b@2.0.0": "excluded", "c@3.0.0": "optional" });
  assert.throws(() => npmLockPackages(JSON.stringify({ lockfileVersion: 1, dependencies: {} })), /unsupported/);
});

test("normalize removes run-specific data, names the scope, maps npm scope and sorts components", () => {
  const scope = SCOPES[1];
  const input = bom([component("npm", "b", "2.0.0"), component("npm", "a", "1.0.0")]);
  const output = normalize(input, scope, { lockfileSha256: "f".repeat(64), sourceSha: "a".repeat(40), toolVersion: "1.56.0",
    scopes: scopeMap(npmLockPackages(NPM)) });
  assert.equal(output.serialNumber, undefined);
  assert.equal(output.metadata.timestamp, undefined);
  assert.equal(output.metadata.component.name, "desktop");
  assert.ok(!JSON.stringify(output).includes("/tmp/akra-sbom-x"));
  assert.deepEqual(output.components.map((entry) => [entry.name, entry.scope]), [["a", "required"], ["b", "excluded"]]);
  const properties = Object.fromEntries(output.metadata.properties.map(({ name, value }) => [name, value]));
  assert.equal(properties["akra:inventory"], "source-lockfile");
  assert.equal(properties["akra:runtime-claim"], "false");
  assert.equal(properties["akra:source-sha"], "a".repeat(40));
  assert.equal(input.serialNumber, "urn:uuid:x", "the input is not changed");
});

test("an invalid document or unsupported schema version is rejected", () => {
  const scope = SCOPES[0];
  const options = { lockfileSha256: "", toolVersion: "1" };
  assert.throws(() => normalize({ bomFormat: "SPDX" }, scope, options), /CycloneDX/);
  assert.throws(() => normalize({ ...bom([]), specVersion: "1.2" }, scope, options), /specVersion/);
  assert.throws(() => normalize({ ...bom([]), components: undefined }, scope, options), /components/);
});

test("coverage reports missing, extra and duplicate components and allows only the scope's own root package", () => {
  const scope = SCOPES[1];
  const expected = npmLockPackages(NPM);
  const result = coverage(bom([component("npm", "a", "1.0.0"), component("npm", "a", "1.0.0", { "bom-ref": "dup" }),
    component("npm", "b", "2.0.0"), component("npm", "root", "1.0.0"), component("npm", "stray", "9.9.9")]), scope, expected,
  { rootPackage: "root@1.0.0" });
  assert.deepEqual(result.missing, ["c@3.0.0"]);
  assert.deepEqual(result.extra, ["stray@9.9.9"]);
  assert.deepEqual(result.duplicates, ["pkg:npm/a@1.0.0"]);
  assert.equal(result.unknownLicenses, 5);
});

test("local absolute paths in the SBOM are found", () => {
  assert.deepEqual(leakedPaths('{"name":"/w/akra-sbom-1/x"}', ["/w/akra-sbom-1"]), ["/w/akra-sbom-1"]);
  assert.deepEqual(leakedPaths('{"path":"/home/runner/work"}', []), ["home directory"]);
  assert.deepEqual(leakedPaths('{"path":"/Cargo.lock","url":"https://example.invalid/home/x"}', ["/w/x"]), []);
});

test("a lockfile that is a link or sits under a linked directory is not read", () => {
  const root = mkdtempSync(join(tmpdir(), "akra-sbom-link-"));
  try {
    mkdirSync(join(root, "real"));
    writeFileSync(join(root, "real", "package-lock.json"), NPM);
    symlinkSync(join(root, "real"), join(root, "desktop"));
    symlinkSync(join(root, "real", "package-lock.json"), join(root, "package-lock.json"));
    assert.equal(regularFile(root, "desktop/package-lock.json"), null);
    assert.equal(regularFile(root, "package-lock.json"), null);
    assert.equal(regularFile(root, "real/package-lock.json"), join(root, "real", "package-lock.json"));
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("a disabled sbom installs nothing", async () => {
  const disabled = { ...policy, tools: policy.tools.map((tool) => tool.id === "sbom" ? { ...tool, mode: "disabled" } : tool) };
  assert.equal(await install(disabled, "/nonexistent", { fetchImpl: () => { throw new Error("no download expected"); } }), null);
});

// A fake runTool that prints a CycloneDX document for the scanned lockfile.
const fakeRun = (make, record = {}) => async (tool, command, args, options) => {
  const scope = args[args.indexOf("--source-name") + 1];
  options.stdout.write(JSON.stringify(make(scope, args)));
  return { tool: tool.id, execution: "completed", findings: "none", coverage: "unverified", publish: "not-attempted",
    exitCode: 0, seconds: 0.1, ...record };
};
const withSource = () => {
  const root = mkdtempSync(join(tmpdir(), "akra-sbom-src-"));
  writeFileSync(join(root, "Cargo.lock"), CARGO);
  writeFileSync(join(root, "package-lock.json"), NPM);
  writeFileSync(join(root, "package.json"), JSON.stringify({ name: "root", version: "1.0.0" }));
  return root;
};
const scopes = [SCOPES[0], SCOPES[2]];
const complete = (scope) => scope === "rust-workspace"
  ? bom([component("cargo", "serde", "1.0.0"), component("cargo", "gitdep", "0.2.0")])
  : bom([component("npm", "a", "1.0.0"), component("npm", "b", "2.0.0"), component("npm", "c", "3.0.0"), component("npm", "root", "1.0.0")]);

test("scan writes one SBOM per scope from an isolated copy and records a source inventory", async () => {
  const root = withSource();
  const out = join(root, "out");
  try {
    let scanned = [];
    const record = await scan(policy, root, "syft", out, { scopes, sourceSha: "a".repeat(40), write: () => {},
      runToolImpl: fakeRun((scope, args) => { scanned.push(args[1]); return complete(scope); }) });
    assert.equal(record.execution, "completed");
    assert.equal(record.findings, "none");
    assert.equal(record.coverage, "source-inventory");
    assert.ok(scanned.every((target) => target.startsWith("dir:") && !target.startsWith(`dir:${root}`)), "the scan root must be a copy");
    const written = JSON.parse(readFileSync(join(out, "repo-tooling.cdx.json"), "utf8"));
    assert.equal(written.metadata.component.name, "repo-tooling");
    assert.ok(summaryMarkdown(sbom, record).includes("| rust-workspace | completed | 2 / 2 | 0 | 0 | 0 | 2 |"));
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("missing components, a missing lockfile, bad output or a failed run are never a clean result", async () => {
  const root = withSource();
  try {
    const partial = await scan(policy, root, "syft", join(root, "o1"), { scopes, write: () => {},
      runToolImpl: fakeRun((scope) => scope === "rust-workspace" ? bom([component("cargo", "serde", "1.0.0")]) : complete(scope)) });
    assert.equal(partial.execution, "completed");
    assert.equal(partial.findings, "present");
    assert.equal(partial.coverage, "partial");
    assert.equal(partial.scopes[0].missing, 1);
    rmSync(join(root, "Cargo.lock"));
    const missing = await scan(policy, root, "syft", join(root, "o2"), { scopes, write: () => {}, runToolImpl: fakeRun(complete) });
    assert.equal(missing.execution, "failed");
    assert.equal(missing.coverage, "unknown");
    const garbage = await scan(policy, root, "syft", join(root, "o3"), { scopes: [SCOPES[2]], write: () => {},
      runToolImpl: async (tool, command, args, options) => { options.stdout.write("panic"); return { execution: "completed", seconds: 0 }; } });
    assert.equal(garbage.execution, "failed");
    const failed = await scan(policy, root, "syft", join(root, "o4"), { scopes: [SCOPES[2]], write: () => {},
      runToolImpl: fakeRun(complete, { execution: "timeout" }) });
    assert.equal(failed.findings, "unknown");
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("an SBOM that leaks the scan path is a tool failure", async () => {
  const root = withSource();
  try {
    const record = await scan(policy, root, "syft", join(root, "o"), { scopes: [SCOPES[2]], write: () => {},
      runToolImpl: fakeRun((scope, args) => ({ ...complete(scope), components: [...complete(scope).components,
        component("npm", "a", "1.0.0", { properties: [{ name: "path", value: args[1].slice(4) }] })] })) });
    assert.equal(record.execution, "failed");
    assert.match(record.scopes[0].error, /local paths/);
  } finally { rmSync(root, { recursive: true, force: true }); }
});
