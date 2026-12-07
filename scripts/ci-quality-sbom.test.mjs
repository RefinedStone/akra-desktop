import assert from "node:assert/strict";
import { test } from "node:test";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SCOPES, SYFT_CONFIG, cargoLockPackages, checkStructure, coverage, identity, install, leakedPaths, normalize, npmLockPackages,
  npmSources, regularFile, resolveSourceSha, scan, scopeMap, summaryMarkdown, syftEnvironment, selfTest } from "./ci-quality-sbom.mjs";

const policy = JSON.parse(readFileSync(new URL("./ci-quality-policy.json", import.meta.url), "utf8"));
const sbom = policy.tools.find((tool) => tool.id === "sbom");
const fixture = (name) => readFileSync(new URL(`./fixtures/ci-quality-sbom/${name}`, import.meta.url), "utf8");

const REGISTRY = "registry+https://github.com/rust-lang/crates.io-index";
const GIT = "git+https://example.invalid/serde#0123456789abcdef0123456789abcdef01234567";
const CARGO = [
  "[[package]]", 'name = "app"', 'version = "0.1.0"', "",
  "[[package]]", 'name = "serde"', 'version = "1.0.0"', `source = "${REGISTRY}"`, "",
  "[[package]]", 'name = "serde"', 'version = "1.0.0"', `source = "${GIT}"`, "",
].join("\n");
const NPM = JSON.stringify({ lockfileVersion: 3, packages: {
  "": { name: "root", version: "1.0.0" },
  "node_modules/a": { version: "1.0.0", resolved: "https://r.invalid/a-1.0.0.tgz" },
  "node_modules/b": { version: "2.0.0", resolved: "https://r.invalid/b-2.0.0.tgz", dev: true },
  "node_modules/c": { version: "3.0.0", resolved: "https://r.invalid/c-3.0.0.tgz", optional: true },
  "node_modules/b/node_modules/a": { version: "1.0.0", resolved: "https://r.invalid/a-1.0.0.tgz", dev: true },
  "node_modules/local": { resolved: "../local", link: true },
} });
const component = (ecosystem, name, version, source, extra = {}) => ({ type: "library", name, version,
  purl: `pkg:${ecosystem}/${name}@${version}`, "bom-ref": `${name}-${version}-${source ?? ""}`,
  ...(source ? { externalReferences: [{ type: "distribution", url: source }] } : {}), ...extra });
const bom = (components, extra = {}) => ({ bomFormat: "CycloneDX", specVersion: "1.6", serialNumber: "urn:uuid:x",
  metadata: { timestamp: "2026-12-03T00:00:00Z", tools: { components: [{ name: "syft" }] },
    component: { "bom-ref": "syft-root", type: "file", name: "/tmp/akra-sbom-x/desktop" } },
  components, ...extra });
const options = { lockfileSha256: "f".repeat(64), sourceSha: "a".repeat(40), toolVersion: "1.56.0" };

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
  assert.deepEqual(environment, { PATH: "/bin", HOME: "/w/home", XDG_CONFIG_HOME: join("/w/home", ".config"), SYFT_CHECK_FOR_APP_UPDATE: "false" });
});

test("Cargo.lock components keep their source; the same name and version from two sources are two packages", () => {
  assert.deepEqual(cargoLockPackages(CARGO).map(identity), [`serde@1.0.0 ${REGISTRY}`, `serde@1.0.0 ${GIT}`]);
  assert.throws(() => cargoLockPackages("[[package]]\nversion = \"1\"\n"), /without name/);
});

test("npm entries keep source and scope; one package at two install paths is one identity", () => {
  const packages = npmLockPackages(NPM);
  assert.equal(packages.length, 4);
  assert.deepEqual(Object.fromEntries(scopeMap(packages)), {
    "a@1.0.0 https://r.invalid/a-1.0.0.tgz": "required", "b@2.0.0 https://r.invalid/b-2.0.0.tgz": "excluded",
    "c@3.0.0 https://r.invalid/c-3.0.0.tgz": "optional" });
  assert.throws(() => npmLockPackages(JSON.stringify({ lockfileVersion: 1, dependencies: {} })), /unsupported/);
});

test("normalize removes run-specific data, names the scope, adds npm sources and scope, and sorts components", () => {
  const scope = SCOPES[1];
  const input = bom([component("npm", "b", "2.0.0", null, { "bom-ref": "pkg:npm/b@2.0.0?package-id=bb" }),
    component("npm", "a", "1.0.0", null, { "bom-ref": "pkg:npm/a@1.0.0?package-id=aa" })]);
  const sources = new Map([["aa", "https://r.invalid/a-1.0.0.tgz"], ["bb", "https://r.invalid/b-2.0.0.tgz"]]);
  const output = normalize(input, scope, { ...options, scopes: scopeMap(npmLockPackages(NPM)), sources });
  assert.equal(output.serialNumber, undefined);
  assert.equal(output.metadata.timestamp, undefined);
  assert.equal(output.metadata.component.name, "desktop");
  assert.ok(!JSON.stringify(output).includes("/tmp/akra-sbom-x"));
  assert.deepEqual(output.components.map((entry) => [entry.name, entry.scope, entry.externalReferences[0].url]),
    [["a", "required", "https://r.invalid/a-1.0.0.tgz"], ["b", "excluded", "https://r.invalid/b-2.0.0.tgz"]]);
  const properties = Object.fromEntries(output.metadata.properties.map(({ name, value }) => [name, value]));
  assert.equal(properties["akra:inventory"], "source-lockfile");
  assert.equal(properties["akra:runtime-claim"], "false");
  assert.equal(properties["akra:source-sha"], "a".repeat(40));
  assert.equal(input.serialNumber, "urn:uuid:x", "the input is not changed");
});

test("dependency references to the replaced root follow the new root reference; dangling references are rejected", () => {
  const scope = SCOPES[2];
  const input = bom([component("npm", "a", "1.0.0", null, { "bom-ref": "ref-a" })],
    { dependencies: [{ ref: "syft-root", dependsOn: ["ref-a"] }, { ref: "ref-a", dependsOn: [] }] });
  const output = normalize(input, scope, options);
  assert.deepEqual(output.dependencies[0], { ref: "akra-scope:repo-tooling", dependsOn: ["ref-a"] });
  assert.throws(() => normalize({ ...input, dependencies: [{ ref: "ref-a", dependsOn: ["gone"] }] }, scope, options), /does not resolve/);
  assert.throws(() => checkStructure({ metadata: { component: { "bom-ref": "r" } }, components: [{ type: "library", name: "x", "bom-ref": "r" }] }),
    /duplicate bom-ref/);
  assert.throws(() => checkStructure({ metadata: { component: { "bom-ref": "r" } }, components: [{ type: "library", name: "x" }] }), /no bom-ref/);
});

test("an invalid document or unsupported schema version is rejected", () => {
  const scope = SCOPES[0];
  assert.throws(() => normalize({ bomFormat: "SPDX" }, scope, options), /CycloneDX/);
  assert.throws(() => normalize({ ...bom([]), specVersion: "1.2" }, scope, options), /specVersion/);
  assert.throws(() => normalize({ ...bom([]), components: undefined }, scope, options), /components/);
});

test("real Syft 1.56.0 output normalizes with npm sources, two left-pad sources stay apart, and coverage is clean", () => {
  const scope = { id: "fixture", ecosystem: "npm", lockfile: "package-lock.json", describes: "fixture" };
  const expected = npmLockPackages(fixture("package-lock.json"));
  const output = normalize(JSON.parse(fixture("syft-1.56.0.cdx.json")), scope,
    { ...options, scopes: scopeMap(expected), sources: npmSources(JSON.parse(fixture("syft-1.56.0.syft.json"))) });
  assert.deepEqual(leakedPaths(output, ["/tmp/akra-sbom-fixture"]), []);
  const result = coverage(output, scope, expected, { rootPackage: identity({ name: "x", version: "1.0.0", source: "" }) });
  assert.deepEqual([result.missing, result.extra, result.duplicates], [[], [], []]);
  assert.equal(output.components.filter((entry) => entry.name === "a").length, 2);
});

test("coverage compares name, version and source, and allows only the scope's own root package", () => {
  const scope = SCOPES[0];
  const onlyRegistry = coverage(bom([component("cargo", "serde", "1.0.0", REGISTRY)]), scope, cargoLockPackages(CARGO));
  assert.deepEqual(onlyRegistry.missing, [`serde@1.0.0 ${GIT}`]);
  const npm = coverage(bom([component("npm", "a", "1.0.0", "https://r.invalid/a-1.0.0.tgz"),
    component("npm", "a", "1.0.0", "https://r.invalid/a-1.0.0.tgz", { "bom-ref": "dup" }),
    component("npm", "b", "2.0.0", "https://r.invalid/b-2.0.0.tgz"), component("npm", "root", "1.0.0"),
    component("npm", "stray", "9.9.9", "https://r.invalid/stray.tgz")]), SCOPES[1], npmLockPackages(NPM),
  { rootPackage: identity({ name: "root", version: "1.0.0", source: "" }) });
  assert.deepEqual(npm.missing, ["c@3.0.0 https://r.invalid/c-3.0.0.tgz"]);
  assert.deepEqual(npm.extra, ["stray@9.9.9 https://r.invalid/stray.tgz"]);
  assert.deepEqual(npm.duplicates, ["a@1.0.0 https://r.invalid/a-1.0.0.tgz"]);
  assert.equal(npm.unknownLicenses, 5);
});

test("local absolute paths are found as whole path tokens in string values, not inside purls or URLs", () => {
  const value = (text) => ({ components: [{ name: text }] });
  assert.deepEqual(leakedPaths(value("/w/akra-sbom-1/x"), ["/w/akra-sbom-1"]), ["/w/akra-sbom-1"]);
  assert.deepEqual(leakedPaths(value("dir:/root/work"), ["/root"]), ["/root", "home directory"]);
  assert.deepEqual(leakedPaths(value("/home/runner/work"), []), ["home directory"]);
  assert.deepEqual(leakedPaths(value("C:\\Users\\me\\repo"), []), ["home directory"]);
  // HOME=/root must not flag a package named root, and URL paths are not local paths.
  assert.deepEqual(leakedPaths({ purl: "pkg:npm/root@1.0.0", ref: "pkg:npm/root@1.0.0?package-id=1",
    url: "https://example.invalid/home/x", file: "/Cargo.lock" }, ["/root", "/w/x"]), []);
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

test("the source SHA is a 40-hex commit or null", () => {
  assert.equal(resolveSourceSha("/x", () => `${"a".repeat(40)}\n`), "a".repeat(40));
  assert.equal(resolveSourceSha("/x", () => "HEAD\n"), null);
  assert.equal(resolveSourceSha("/x", () => { throw new Error("not a repository"); }), null);
});

test("a disabled sbom installs and self-tests nothing", async () => {
  const disabled = { ...policy, tools: policy.tools.map((tool) => tool.id === "sbom" ? { ...tool, mode: "disabled" } : tool) };
  assert.equal(await install(disabled, "/nonexistent", { fetchImpl: () => { throw new Error("no download expected"); } }), null);
  assert.equal(await selfTest(disabled, "/nonexistent"), null);
});

// A fake runTool that writes the CycloneDX and syft-json outputs to the files named by `-o format=file`.
const outputs = (args) => Object.fromEntries(args.flatMap((arg, index) => (args[index - 1] === "-o" ? [arg.split("=")] : [])));
const fakeRun = (make, record = {}) => async (tool, command, args) => {
  const scope = args[args.indexOf("--source-name") + 1];
  const files = outputs(args);
  writeFileSync(files["cyclonedx-json"], JSON.stringify(make(scope, args)));
  writeFileSync(files["syft-json"], JSON.stringify({ artifacts: [] }));
  return { tool: tool.id, execution: "completed", findings: "none", coverage: "unverified", publish: "not-attempted",
    exitCode: 0, seconds: 0.1, ...record };
};
const withSource = () => {
  const root = mkdtempSync(join(tmpdir(), "akra-sbom-src-"));
  writeFileSync(join(root, "Cargo.lock"), CARGO);
  writeFileSync(join(root, "package-lock.json"), JSON.stringify({ lockfileVersion: 3, packages: {
    "": { name: "root", version: "1.0.0" }, "node_modules/a": { version: "1.0.0" } } }));
  writeFileSync(join(root, "package.json"), JSON.stringify({ name: "root", version: "1.0.0" }));
  return root;
};
const scopes = [SCOPES[0], SCOPES[2]];
const complete = (scope) => scope === "rust-workspace"
  ? bom([component("cargo", "serde", "1.0.0", REGISTRY), component("cargo", "serde", "1.0.0", GIT)])
  : bom([component("npm", "a", "1.0.0"), component("npm", "root", "1.0.0", null, { "bom-ref": "root" })]);
const manifestOf = (out) => JSON.parse(readFileSync(join(out, "manifest.json"), "utf8"));

test("scan writes validated SBOMs from isolated copies and a manifest of a complete source inventory", async () => {
  const root = withSource();
  const out = join(root, "out");
  try {
    const scanned = [];
    const record = await scan(policy, root, "syft", out, { scopes, sourceSha: "a".repeat(40), write: () => {},
      runToolImpl: fakeRun((scope, args) => { scanned.push(args[1]); return complete(scope); }) });
    assert.equal(record.execution, "completed");
    assert.equal(record.findings, "none");
    assert.equal(record.coverage, "source-inventory");
    assert.ok(scanned.every((target) => target.startsWith("dir:") && !target.startsWith(`dir:${root}`)), "the scan root must be a copy");
    assert.deepEqual(readdirSync(out).sort(), ["manifest.json", "repo-tooling.cdx.json", "rust-workspace.cdx.json"]);
    const manifest = manifestOf(out);
    assert.equal(manifest.complete, true);
    assert.equal(manifest.runtimeClaim, false);
    assert.ok(summaryMarkdown(sbom, record).includes("| rust-workspace | completed | 2 / 2 | 0 | 0 | 0 | 2 |"));
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("a partial or failed run says so in the manifest and publishes only validated SBOMs", async () => {
  const root = withSource();
  try {
    const partial = await scan(policy, root, "syft", join(root, "o1"), { scopes, write: () => {},
      runToolImpl: fakeRun((scope) => scope === "rust-workspace" ? bom([component("cargo", "serde", "1.0.0", REGISTRY)]) : complete(scope)) });
    assert.deepEqual([partial.execution, partial.findings, partial.coverage], ["completed", "present", "partial"]);
    assert.equal(partial.scopes[0].missing, 1);
    assert.equal(manifestOf(join(root, "o1")).complete, false);
    const leaking = await scan(policy, root, "syft", join(root, "o2"), { scopes, write: () => {},
      runToolImpl: fakeRun((scope, args) => scope === "rust-workspace"
        ? { ...complete(scope), components: [...complete(scope).components, component("cargo", "x", "1", REGISTRY, { name: args[1].slice(4) })] }
        : complete(scope)) });
    assert.equal(leaking.execution, "failed");
    assert.match(leaking.scopes[0].error, /local paths/);
    assert.deepEqual(readdirSync(join(root, "o2")).sort(), ["manifest.json", "repo-tooling.cdx.json"]);
    assert.equal(manifestOf(join(root, "o2")).scopes[0].file, null);
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("a missing lockfile, bad output, a failed run or a used output directory are never a clean result", async () => {
  const root = withSource();
  try {
    const used = join(root, "used");
    mkdirSync(used);
    writeFileSync(join(used, "rust-workspace.cdx.json"), "{}");
    const stale = await scan(policy, root, "syft", used, { scopes, write: () => {}, runToolImpl: fakeRun(complete) });
    assert.equal(stale.execution, "failed");
    assert.match(stale.error, /not empty/);
    const garbage = await scan(policy, root, "syft", join(root, "o3"), { scopes: [SCOPES[2]], write: () => {},
      runToolImpl: async (tool, command, args) => {
        const files = outputs(args);
        writeFileSync(files["cyclonedx-json"], "panic");
        writeFileSync(files["syft-json"], "{}");
        return { execution: "completed", seconds: 0 };
      } });
    assert.equal(garbage.execution, "failed");
    const failed = await scan(policy, root, "syft", join(root, "o4"), { scopes: [SCOPES[2]], write: () => {},
      runToolImpl: fakeRun(complete, { execution: "timeout" }) });
    assert.equal(failed.findings, "unknown");
    rmSync(join(root, "Cargo.lock"));
    const missing = await scan(policy, root, "syft", join(root, "o5"), { scopes, write: () => {}, runToolImpl: fakeRun(complete) });
    assert.equal(missing.execution, "failed");
    assert.equal(missing.coverage, "unknown");
  } finally { rmSync(root, { recursive: true, force: true }); }
});
