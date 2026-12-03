#!/usr/bin/env node
// Source-lockfile SBOMs with Syft (#3103). Runs through the common quality contract (ci-quality-bench.mjs):
// pinned binary, separate execution/findings/coverage states. These SBOMs describe what the lockfiles
// declare. They are not runtime SBOMs of the shipped native archives or npm packages: those are generated
// from the final release bytes, which this check does not touch.
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { appendFileSync, copyFileSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { PassThrough } from "node:stream";
import { fileURLToPath, pathToFileURL } from "node:url";
import { installArchive, policyDigest, prefixLines, runTool, validatePolicy } from "./ci-quality-bench.mjs";

const DEFAULT_POLICY = join(dirname(fileURLToPath(import.meta.url)), "ci-quality-policy.json");
export const SPEC_VERSIONS = ["1.5", "1.6", "1.7"];

// Trusted scope list. Each scope is one lockfile, copied alone into an empty directory before the scan,
// so the scan root never contains .git, node_modules, caches, logs or other local state.
export const SCOPES = [
  { id: "rust-workspace", ecosystem: "cargo", lockfile: "Cargo.lock", manifest: "Cargo.toml",
    describes: "native akra source lockfile: all targets and features, including build and dev dependencies" },
  { id: "desktop", ecosystem: "npm", lockfile: "desktop/package-lock.json", manifest: "desktop/package.json",
    describes: "Electron desktop source lockfile: runtime, optional and dev entries, marked by scope" },
  { id: "repo-tooling", ecosystem: "npm", lockfile: "package-lock.json", manifest: "package.json",
    describes: "repository development tooling, not shipped" },
];

// Trusted Syft configuration. No network: no update check, no remote license lookups.
export const SYFT_CONFIG = [
  "check-for-app-update: false",
  "javascript:",
  "  include-dev-dependencies: true",
  "  search-remote-licenses: false",
  "golang:",
  "  search-remote-licenses: false",
  "python:",
  "  search-remote-licenses: false",
  "",
].join("\n");

const findTool = (policy) => {
  const tool = policy.tools.find((entry) => entry.id === "sbom");
  if (!tool) throw new Error("the policy has no sbom entry");
  return tool;
};

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

/** A regular file whose path has no symbolic link in any component, or null. */
export function regularFile(root, relativePath) {
  const parts = relativePath.split("/");
  for (let index = 0; index < parts.length; index += 1) {
    const path = join(root, ...parts.slice(0, index + 1));
    if (!existsSync(path)) return null;
    const entry = lstatSync(path);
    if (entry.isSymbolicLink()) return null;
    if (index === parts.length - 1 ? !entry.isFile() : !entry.isDirectory()) return null;
  }
  return join(root, ...parts);
}

/** Registry and git packages of a Cargo.lock, with their source. Workspace members have no source and are not components. */
export function cargoLockPackages(text) {
  const packages = [];
  for (const block of text.split(/^\[\[package\]\]\s*$/m).slice(1)) {
    const field = (name) => block.match(new RegExp(`^${name} = "([^"]*)"`, "m"))?.[1];
    const name = field("name");
    const version = field("version");
    if (!name || !version) throw new Error("Cargo.lock package without name or version");
    const source = field("source");
    if (source) packages.push({ name, version, source, scope: null });
  }
  return packages;
}

/** Installed entries of an npm lockfile (v2/v3 `packages` map), with their resolved source and dev/optional scope. */
export function npmLockPackages(text) {
  const lock = JSON.parse(text);
  if (!lock.packages || typeof lock.packages !== "object") throw new Error("npm lockfile v1 has no packages map; unsupported");
  const packages = [];
  for (const [path, entry] of Object.entries(lock.packages)) {
    if (!path || entry.link) continue;
    const name = entry.name ?? path.split("node_modules/").at(-1);
    if (!name || !entry.version) throw new Error(`npm lockfile entry without name or version: ${path}`);
    packages.push({ name, version: entry.version, source: entry.resolved ?? "",
      scope: entry.dev ? "excluded" : entry.optional ? "optional" : "required" });
  }
  return packages;
}

// A package is the same package only with the same name, version and source (registry, git URL, tarball).
// npm installs one package at several node_modules paths; those copies are one component.
export const identity = ({ name, version, source }) => `${name}@${version} ${source ?? ""}`;
const byCodeUnit = (left, right) => (left < right ? -1 : left > right ? 1 : 0);
const RANK = { required: 0, optional: 1, excluded: 2 };

/** One scope per package identity; an entry needed at runtime anywhere wins over a dev-only copy. */
export function scopeMap(packages) {
  const map = new Map();
  for (const entry of packages) {
    const previous = map.get(identity(entry));
    if (!previous || RANK[entry.scope] < RANK[previous]) map.set(identity(entry), entry.scope);
  }
  return map;
}

const prefix = { cargo: "pkg:cargo/", npm: "pkg:npm/" };
const libraries = (bom, ecosystem) => (bom.components ?? []).filter((component) => component.purl?.startsWith(prefix[ecosystem]));
const distribution = (component) => component.externalReferences?.find((reference) => reference.type === "distribution")?.url ?? "";
const componentIdentity = (component) => identity({ name: component.name, version: component.version, source: distribution(component) });
const packageId = (component) => component["bom-ref"]?.match(/[?&]package-id=([^&]+)/)?.[1];

/** npm resolved sources by Syft package id, from the syft-json output (CycloneDX output drops them). */
export function npmSources(syftJson) {
  const map = new Map();
  for (const artifact of syftJson?.artifacts ?? []) {
    if (artifact.type === "npm" && artifact.id) map.set(artifact.id, artifact.metadata?.resolved ?? "");
  }
  return map;
}

/** Basic CycloneDX structure: unique bom-refs, typed and named components, and resolvable dependency references. */
export function checkStructure(bom) {
  const refs = new Set();
  const add = (ref, where) => {
    if (typeof ref !== "string" || !ref) throw new Error(`${where} has no bom-ref`);
    if (refs.has(ref)) throw new Error(`duplicate bom-ref ${ref}`);
    refs.add(ref);
  };
  add(bom.metadata?.component?.["bom-ref"], "metadata.component");
  for (const component of bom.components) {
    if (typeof component.type !== "string" || typeof component.name !== "string") throw new Error("component without type or name");
    add(component["bom-ref"], `component ${component.name}`);
  }
  if (bom.dependencies !== undefined && !Array.isArray(bom.dependencies)) throw new Error("dependencies is not a list");
  for (const dependency of bom.dependencies ?? []) {
    for (const ref of [dependency.ref, ...(dependency.dependsOn ?? [])]) {
      if (!refs.has(ref)) throw new Error(`dependency reference ${ref} does not resolve`);
    }
  }
  return bom;
}

/**
 * Deterministic SBOM: no timestamp or serial number, a scope name instead of the scan path (dependency
 * references follow the new root reference), npm sources and scopes from the lockfile, sorted components,
 * and provenance properties.
 */
export function normalize(bom, scope, { lockfileSha256, sourceSha, toolVersion, scopes, sources }) {
  if (bom?.bomFormat !== "CycloneDX") throw new Error("not a CycloneDX document");
  if (!SPEC_VERSIONS.includes(bom.specVersion)) throw new Error(`unsupported CycloneDX specVersion ${bom.specVersion}`);
  if (!Array.isArray(bom.components)) throw new Error("CycloneDX document without components");
  const copy = structuredClone(bom);
  delete copy.serialNumber;
  const oldRoot = bom.metadata?.component?.["bom-ref"];
  const newRoot = `akra-scope:${scope.id}`;
  copy.metadata = {
    tools: copy.metadata?.tools,
    component: { "bom-ref": newRoot, type: "application", name: scope.id, version: sourceSha ?? "unknown" },
    properties: [
      { name: "akra:inventory", value: "source-lockfile" },
      { name: "akra:runtime-claim", value: "false" },
      { name: "akra:scope", value: scope.id },
      { name: "akra:describes", value: scope.describes },
      { name: "akra:lockfile", value: scope.lockfile },
      { name: "akra:lockfile-sha256", value: lockfileSha256 },
      { name: "akra:source-sha", value: sourceSha ?? "unknown" },
      { name: "akra:tool", value: `syft@${toolVersion}` },
    ],
  };
  const remap = (ref) => (oldRoot && ref === oldRoot ? newRoot : ref);
  for (const dependency of copy.dependencies ?? []) {
    dependency.ref = remap(dependency.ref);
    if (dependency.dependsOn) dependency.dependsOn = dependency.dependsOn.map(remap);
  }
  for (const component of copy.components) {
    if (!component.purl?.startsWith("pkg:npm/")) continue;
    const resolved = sources?.get(packageId(component));
    if (resolved) component.externalReferences = [...(component.externalReferences ?? []), { url: resolved, type: "distribution" }];
    const mapped = scopes?.get(componentIdentity(component));
    if (mapped) component.scope = mapped;
  }
  const order = (component) => `${component.purl ?? ""}\u0000${distribution(component)}\u0000${component["bom-ref"] ?? ""}\u0000${component.name ?? ""}`;
  copy.components.sort((left, right) => byCodeUnit(order(left), order(right)));
  return checkStructure(copy);
}

const BEFORE = new Set(["", " ", "\t", "\n", "\"", "'", "=", ":", "(", ",", ";"]);
const AFTER = new Set(["", "/", "\\", " ", "\t", "\n", "\"", "'", ")", ",", ";"]);

/** True when <path> appears in <value> as a whole path token, not as part of a purl or URL. */
function containsPath(value, path) {
  for (let index = value.indexOf(path); index >= 0; index = value.indexOf(path, index + 1)) {
    if (BEFORE.has(value[index - 1] ?? "") && AFTER.has(value[index + path.length] ?? "")) return true;
  }
  return false;
}
const HOME_PATH = /(?:^|[\s"'=:(,;])(?:\/Users\/|\/home\/|\/root\/|[A-Za-z]:\\Users\\)/;

/** Local absolute paths in the string values of an SBOM: the given paths as whole tokens, or any user home path. */
export function leakedPaths(bom, paths) {
  const found = new Set();
  const visit = (value) => {
    if (typeof value === "string") {
      for (const path of paths) if (path && path.length > 1 && containsPath(value, path)) found.add(path);
      if (HOME_PATH.test(value)) found.add("home directory");
    } else if (value && typeof value === "object") {
      Object.values(value).forEach(visit);
    }
  };
  visit(bom);
  return [...found].sort(byCodeUnit);
}

/** Lockfile packages missing from the SBOM, unexpected SBOM packages, and duplicate package identities. */
export function coverage(bom, scope, expected, { rootPackage } = {}) {
  const found = libraries(bom, scope.ecosystem);
  const got = new Set(found.map(componentIdentity));
  const want = new Set(expected.map(identity));
  const missing = [...want].filter((entry) => !got.has(entry)).sort(byCodeUnit);
  const extra = [...got].filter((entry) => !want.has(entry) && entry !== rootPackage).sort(byCodeUnit);
  const seen = new Map();
  for (const component of found) seen.set(componentIdentity(component), (seen.get(componentIdentity(component)) ?? 0) + 1);
  const duplicates = [...seen].filter(([, count]) => count > 1).map(([entry]) => entry).sort(byCodeUnit);
  const unknownLicenses = found.filter((component) => !component.licenses?.length).length;
  return { expected: want.size, components: found.length, missing, extra, duplicates, unknownLicenses };
}

export async function install(policy, directory, options) {
  const tool = findTool(policy);
  if (tool.mode === "disabled") return null;
  if (!tool.download) throw new Error("sbom needs a download entry");
  return installArchive({ url: tool.download, pin: tool.pin, binary: "syft" }, directory, options);
}

const collector = () => {
  const stream = new PassThrough();
  const chunks = [];
  stream.on("data", (chunk) => chunks.push(chunk));
  return { stream, text: () => Buffer.concat(chunks).toString() };
};

/** Environment without Syft overrides, tokens or the user's config locations. */
export function syftEnvironment(home, environment = process.env) {
  const copy = Object.fromEntries(Object.entries(environment).filter(([name]) => !/^SYFT_/.test(name)
    && !["GITHUB_TOKEN", "GH_TOKEN", "ACTIONS_RUNTIME_TOKEN", "ACTIONS_ID_TOKEN_REQUEST_TOKEN"].includes(name)));
  return { ...copy, HOME: home, XDG_CONFIG_HOME: join(home, ".config"), SYFT_CHECK_FOR_APP_UPDATE: "false" };
}

const failedScope = (scope, error) => ({ scope: scope.id, execution: "failed", error });

/** Generates and checks one scope. Returns the scope result and, when it completed, the normalized SBOM. */
async function scanScope(policy, root, binary, scope, work, { runToolImpl, write, sourceSha }) {
  const tool = findTool(policy);
  const lockfile = regularFile(root, scope.lockfile);
  if (!lockfile) return { result: failedScope(scope, `${scope.lockfile} is missing, not a regular file, or under a link`) };
  const lockText = readFileSync(lockfile, "utf8");
  let expected;
  try { expected = scope.ecosystem === "cargo" ? cargoLockPackages(lockText) : npmLockPackages(lockText); } catch (error) {
    return { result: failedScope(scope, error.message) };
  }
  const scanRoot = join(work, scope.id);
  mkdirSync(scanRoot, { recursive: true });
  copyFileSync(lockfile, join(scanRoot, basename(scope.lockfile)));
  const manifest = regularFile(root, scope.manifest);
  if (manifest) copyFileSync(manifest, join(scanRoot, basename(scope.manifest)));
  // Two outputs of one scan: CycloneDX is published, syft-json only supplies npm resolved sources.
  const cdxFile = join(work, `${scope.id}.raw.cdx.json`);
  const syftFile = join(work, `${scope.id}.syft.json`);
  const out = collector();
  const err = collector();
  const record = await runToolImpl(tool, binary, ["scan", `dir:${scanRoot}`, "-c", join(work, "syft.yaml"), "-q",
    "--source-name", scope.id, "--source-version", sourceSha ?? "unknown", "-o", `cyclonedx-json=${cdxFile}`, "-o", `syft-json=${syftFile}`],
  { stdout: out.stream, stderr: err.stream, cwd: work, env: syftEnvironment(join(work, "home")) });
  prefixLines(err.text(), `syft ${scope.id} stderr: `, write);
  prefixLines(out.text(), `syft ${scope.id} stdout: `, write);
  if (record.execution !== "completed") return { result: { scope: scope.id, execution: record.execution, seconds: record.seconds, exitCode: record.exitCode } };
  let bom;
  try {
    const scopes = scope.ecosystem === "npm" ? scopeMap(expected) : null;
    const sources = scope.ecosystem === "npm" ? npmSources(JSON.parse(readFileSync(syftFile, "utf8"))) : null;
    bom = normalize(JSON.parse(readFileSync(cdxFile, "utf8")), scope, { lockfileSha256: sha256(lockText), sourceSha,
      toolVersion: tool.version, scopes, sources });
  } catch (error) {
    return { result: { ...failedScope(scope, `syft output is not a valid SBOM: ${error.message}`), seconds: record.seconds } };
  }
  const leaks = leakedPaths(bom, [work, resolve(root), homedir()]);
  if (leaks.length) return { result: { ...failedScope(scope, `the SBOM contains local paths (${leaks.length})`), seconds: record.seconds } };
  let rootPackage;
  if (manifest && scope.ecosystem === "npm") {
    const pkg = JSON.parse(readFileSync(manifest, "utf8"));
    // The scanned project itself has no resolved source.
    rootPackage = pkg.name && pkg.version ? identity({ name: pkg.name, version: pkg.version, source: "" }) : undefined;
  }
  const checked = coverage(bom, scope, expected, { rootPackage });
  return {
    result: { scope: scope.id, execution: "completed", seconds: record.seconds, lockfile: scope.lockfile,
      lockfileSha256: sha256(lockText), ...checked, missing: checked.missing.length, extra: checked.extra.length,
      duplicates: checked.duplicates.length,
      samples: { missing: checked.missing.slice(0, 5), extra: checked.extra.slice(0, 5), duplicates: checked.duplicates.slice(0, 5) } },
    bom,
  };
}

const writeAtomic = (path, text) => {
  writeFileSync(`${path}.partial`, text);
  renameSync(`${path}.partial`, path);
};

/**
 * Generates one SBOM per trusted scope into <outDirectory> and returns a run record. The directory must be
 * new or empty, so files of an earlier run cannot mix in. Only SBOMs that passed the structure and leak
 * checks are written; manifest.json lists every scope and says whether the inventory is complete.
 */
export async function scan(policy, root, binary, outDirectory, { runToolImpl = runTool, write = (line) => console.log(line), sourceSha, scopes = SCOPES } = {}) {
  const tool = findTool(policy);
  const startedAt = new Date().toISOString();
  const base = { tool: tool.id, version: tool.version, mode: tool.mode, startedAt, publish: "not-attempted" };
  if (existsSync(outDirectory) && readdirSync(outDirectory).length) {
    return { ...base, execution: "failed", findings: "unknown", coverage: "unknown", seconds: 0, scopes: [],
      error: "the SBOM output directory is not empty" };
  }
  mkdirSync(outDirectory, { recursive: true });
  const work = mkdtempSync(join(tmpdir(), "akra-sbom-"));
  const results = [];
  try {
    writeFileSync(join(work, "syft.yaml"), SYFT_CONFIG);
    mkdirSync(join(work, "home"), { recursive: true });
    for (const scope of scopes) {
      const { result, bom } = await scanScope(policy, root, binary, scope, work, { runToolImpl, write, sourceSha });
      if (bom) {
        result.file = `${scope.id}.cdx.json`;
        writeAtomic(join(outDirectory, result.file), JSON.stringify(bom, null, 2) + "\n");
      }
      results.push(result);
    }
  } finally { rmSync(work, { recursive: true, force: true }); }
  const completed = results.every((result) => result.execution === "completed");
  const gaps = results.some((result) => result.missing || result.extra || result.duplicates);
  const missing = results.some((result) => result.missing);
  const record = {
    ...base,
    execution: completed ? "completed" : "failed",
    findings: completed ? (gaps ? "present" : "none") : "unknown",
    // A source-lockfile inventory never claims runtime coverage of shipped artifacts.
    coverage: completed ? (missing ? "partial" : "source-inventory") : "unknown",
    seconds: results.reduce((total, result) => total + (result.seconds ?? 0), 0),
    scopes: results,
  };
  writeAtomic(join(outDirectory, "manifest.json"), JSON.stringify({
    schema: "akra.ci-quality.sbom-manifest/1", inventory: "source-lockfile", runtimeClaim: false,
    complete: completed && !gaps, sourceSha: sourceSha ?? null, tool: `syft@${tool.version}`,
    scopes: results.map((result) => ({ scope: result.scope, file: result.file ?? null, execution: result.execution,
      missing: result.missing ?? null, extra: result.extra ?? null, duplicates: result.duplicates ?? null, error: result.error ?? null })),
  }, null, 2) + "\n");
  return record;
}

// Synthetic fixtures. The SBOM must hold exactly the lockfile packages, with sources and npm dev/optional scopes.
// The same name and version from two sources must stay two components; one package installed at two npm
// paths must stay one.
const GIT_REV = "0123456789abcdef0123456789abcdef01234567";
const CARGO_REGISTRY = "registry+https://github.com/rust-lang/crates.io-index";
const CARGO_GIT = `git+https://github.com/serde-rs/serde?rev=fixture#${GIT_REV}`;
const NPM_GIT = `git+ssh://git@github.com/example/left-pad.git#${GIT_REV}`;
const FIXTURE_CARGO = [
  "version = 4", "",
  "[[package]]", 'name = "fixture-app"', 'version = "0.1.0"', 'dependencies = ["serde"]', "",
  "[[package]]", 'name = "serde"', 'version = "1.0.200"', `source = "${CARGO_REGISTRY}"`,
  'checksum = "ddc6f9cc94d67c0e21aaf7eda3a010fd3af78ebf6e096aa6e2e13c79749cce4f"', "",
  "[[package]]", 'name = "serde"', 'version = "1.0.200"', `source = "${CARGO_GIT}"`, "",
  "[[package]]", 'name = "itoa"', 'version = "1.0.11"', `source = "${CARGO_REGISTRY}"`,
  'checksum = "49f1f14873335454500d59611f1cf4a4b0f786f9ac11f4312a78e4cf2566695b"', "",
].join("\n");
const LEFT_PAD = "https://registry.npmjs.org/left-pad/-/left-pad-1.3.0.tgz";
const FIXTURE_NPM = JSON.stringify({
  name: "fixture-desktop", version: "1.0.0", lockfileVersion: 3, requires: true,
  packages: {
    "": { name: "fixture-desktop", version: "1.0.0", dependencies: { "left-pad": "1.3.0" }, devDependencies: { "is-number": "7.0.0" } },
    "node_modules/left-pad": { version: "1.3.0", resolved: LEFT_PAD, integrity: "sha512-fixture", license: "WTFPL" },
    "node_modules/is-number": { version: "7.0.0", resolved: "https://registry.npmjs.org/is-number/-/is-number-7.0.0.tgz", dev: true, license: "MIT" },
    "node_modules/is-number/node_modules/left-pad": { version: "1.3.0", resolved: LEFT_PAD, integrity: "sha512-fixture", dev: true, license: "WTFPL" },
    "node_modules/fsevents": { version: "2.3.3", resolved: "https://registry.npmjs.org/fsevents/-/fsevents-2.3.3.tgz", optional: true, os: ["darwin"], license: "MIT" },
    "node_modules/fsevents/node_modules/left-pad": { version: "1.3.0", resolved: NPM_GIT, optional: true, license: "WTFPL" },
  },
}, null, 2);
const FIXTURE_SCOPES = [
  { id: "fixture-rust", ecosystem: "cargo", lockfile: "Cargo.lock", manifest: "Cargo.toml", describes: "fixture" },
  { id: "fixture-npm", ecosystem: "npm", lockfile: "web/package-lock.json", manifest: "web/package.json", describes: "fixture" },
];

/** Runs the pinned binary against the fixtures. Any miss, extra, leak, wrong source or scope, or nondeterminism is a tool failure. */
export async function selfTest(policy, binary, options = {}) {
  const directory = mkdtempSync(join(tmpdir(), "akra-sbom-fixture-"));
  try {
    const root = join(directory, "source");
    mkdirSync(join(root, "web"), { recursive: true });
    writeFileSync(join(root, "Cargo.lock"), FIXTURE_CARGO);
    writeFileSync(join(root, "Cargo.toml"), '[package]\nname = "fixture-app"\nversion = "0.1.0"\n');
    writeFileSync(join(root, "web", "package-lock.json"), FIXTURE_NPM);
    writeFileSync(join(root, "web", "package.json"), JSON.stringify({ name: "fixture-desktop", version: "1.0.0" }));
    const run = async (name) => {
      const out = join(directory, name);
      const record = await scan(policy, root, binary, out, { ...options, write: () => {}, sourceSha: "0".repeat(40), scopes: FIXTURE_SCOPES });
      return { record, files: FIXTURE_SCOPES.map((scope) => readFileSync(join(out, `${scope.id}.cdx.json`), "utf8")) };
    };
    const first = await run("first");
    if (first.record.execution !== "completed" || first.record.findings !== "none" || first.record.coverage !== "source-inventory") {
      throw new Error(`self-test: expected a clean source inventory, got ${JSON.stringify(first.record.scopes)}`);
    }
    const [rust, npm] = first.files.map((text) => JSON.parse(text));
    const ids = (bom, ecosystem) => libraries(bom, ecosystem).map(componentIdentity).sort(byCodeUnit);
    const wantCargo = [`itoa@1.0.11 ${CARGO_REGISTRY}`, `serde@1.0.200 ${CARGO_GIT}`, `serde@1.0.200 ${CARGO_REGISTRY}`].sort(byCodeUnit);
    if (ids(rust, "cargo").join("|") !== wantCargo.join("|")) throw new Error(`self-test: cargo components ${ids(rust, "cargo")}`);
    const leftPads = libraries(npm, "npm").filter((component) => component.name === "left-pad").map(distribution).sort(byCodeUnit);
    if (leftPads.join("|") !== [LEFT_PAD, NPM_GIT].sort(byCodeUnit).join("|")) throw new Error(`self-test: npm sources ${leftPads}`);
    const scopeOf = (name, source) => libraries(npm, "npm").find((component) => component.name === name
      && (!source || distribution(component) === source))?.scope;
    if (scopeOf("left-pad", LEFT_PAD) !== "required" || scopeOf("is-number") !== "excluded" || scopeOf("fsevents") !== "optional") {
      throw new Error("self-test: npm dev/optional scopes are not kept");
    }
    const second = await run("second");
    if (second.files.join("\n") !== first.files.join("\n")) throw new Error("self-test: two runs gave different SBOMs");
    // A tampered SBOM without the git copy of serde must show exactly that package as missing.
    const tampered = structuredClone(rust);
    tampered.components = tampered.components.filter((component) => distribution(component) !== CARGO_GIT);
    const gap = coverage(tampered, FIXTURE_SCOPES[0], cargoLockPackages(FIXTURE_CARGO));
    if (gap.missing.join() !== `serde@1.0.200 ${CARGO_GIT}`) throw new Error("self-test: a removed git source was not reported");
    return { components: { cargo: ids(rust, "cargo").length, npm: ids(npm, "npm").length }, deterministic: true, tamperDetected: true };
  } finally { rmSync(directory, { recursive: true, force: true }); }
}

const loadPolicy = (path = process.env.AKRA_CI_QUALITY_POLICY || DEFAULT_POLICY) => validatePolicy(JSON.parse(readFileSync(path, "utf8")));

export function summaryMarkdown(tool, record) {
  const rows = record.scopes.map((scope) => `| ${scope.scope} | ${scope.execution} | ${scope.components ?? "-"} / ${scope.expected ?? "-"} | ${scope.missing ?? "-"} | ${scope.extra ?? "-"} | ${scope.duplicates ?? "-"} | ${scope.unknownLicenses ?? "-"} |`);
  return [`### SBOM (Syft ${tool.version}, ${tool.mode}, source lockfiles)`, "",
    `- execution: ${record.execution}, findings: ${record.findings}, coverage: ${record.coverage}${record.error ? ` (${record.error})` : ""}`,
    "- These are source-lockfile inventories, not runtime SBOMs of the shipped archives or npm packages.", "",
    "| scope | execution | components / lockfile | missing | extra | duplicates | no license |", "|---|---|---:|---:|---:|---:|---:|",
    ...rows, ""].join("\n");
}

/** The 40-hex HEAD commit of <root>, or null. */
export function resolveSourceSha(root, run = execFileSync) {
  try {
    const sha = run("git", ["-C", root, "rev-parse", "HEAD"], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();
    return /^[0-9a-f]{40}$/.test(sha) ? sha : null;
  } catch { return null; }
}

export async function main(args) {
  const [command, ...rest] = args;
  const policy = loadPolicy();
  const tool = findTool(policy);
  if (command === "install") {
    if (!rest[0]) throw new Error("usage: install <directory>");
    console.log(await install(policy, rest[0]) ? "installed syft" : "sbom is disabled; nothing installed");
  } else if (command === "self-test") {
    if (!rest[0]) throw new Error("usage: self-test <bin-directory>");
    console.log(JSON.stringify(await selfTest(policy, join(resolve(rest[0]), "syft"))));
  } else if (command === "scan") {
    const [binDirectory, root, outDirectory] = rest;
    if (!binDirectory || !root || !outDirectory) throw new Error("usage: scan <bin-directory> <source-root> <sbom-directory>");
    if (tool.mode === "disabled") { console.log("sbom is disabled in the trusted policy"); return; }
    const sourceSha = resolveSourceSha(root);
    // In CI the provenance must be known; a local run may record "unknown".
    const scanned = sourceSha || process.env.GITHUB_ACTIONS !== "true"
      ? await scan(policy, root, join(resolve(binDirectory), "syft"), outDirectory, { sourceSha: sourceSha ?? undefined })
      : { tool: tool.id, version: tool.version, mode: tool.mode, execution: "failed", findings: "unknown", coverage: "unknown",
        publish: "not-attempted", seconds: 0, scopes: [], error: "the source commit SHA could not be read" };
    const record = { ...scanned, policyDigest: policyDigest(policy), commit: sourceSha, runId: process.env.GITHUB_RUN_ID,
      attempt: process.env.GITHUB_RUN_ATTEMPT };
    const results = process.env.AKRA_CI_QUALITY_RESULTS || "artifacts/ci-quality";
    mkdirSync(results, { recursive: true });
    appendFileSync(join(results, "runs.jsonl"), JSON.stringify(record) + "\n");
    const summary = summaryMarkdown(tool, record);
    console.log(summary);
    if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, summary + "\n");
    // Advisory: coverage gaps never fail the step. A tool failure does.
    process.exitCode = record.execution === "completed" ? (tool.mode === "enforced" && record.findings === "present" ? 1 : 0) : 1;
  } else {
    throw new Error("usage: ci-quality-sbom.mjs <install|self-test|scan>");
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await main(process.argv.slice(2));
}
