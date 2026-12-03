#!/usr/bin/env node
// Source-lockfile SBOMs with Syft (#3103). Runs through the common quality contract (ci-quality-bench.mjs):
// pinned binary, separate execution/findings/coverage states. These SBOMs describe what the lockfiles
// declare. They are not runtime SBOMs of the shipped native archives or npm packages: those are generated
// from the final release bytes, which this check does not touch.
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { appendFileSync, copyFileSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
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

/** Registry and git packages of a Cargo.lock. Workspace members have no source and are not components. */
export function cargoLockPackages(text) {
  const packages = [];
  for (const block of text.split(/^\[\[package\]\]\s*$/m).slice(1)) {
    const field = (name) => block.match(new RegExp(`^${name} = "([^"]*)"`, "m"))?.[1];
    const name = field("name");
    const version = field("version");
    if (!name || !version) throw new Error("Cargo.lock package without name or version");
    if (field("source")) packages.push({ name, version, scope: null });
  }
  return packages;
}

/** Installed entries of an npm lockfile (v2/v3 `packages` map), with their dev/optional scope. */
export function npmLockPackages(text) {
  const lock = JSON.parse(text);
  if (!lock.packages || typeof lock.packages !== "object") throw new Error("npm lockfile v1 has no packages map; unsupported");
  const packages = [];
  for (const [path, entry] of Object.entries(lock.packages)) {
    if (!path || entry.link) continue;
    const name = entry.name ?? path.split("node_modules/").at(-1);
    if (!name || !entry.version) throw new Error(`npm lockfile entry without name or version: ${path}`);
    packages.push({ name, version: entry.version, scope: entry.dev ? "excluded" : entry.optional ? "optional" : "required" });
  }
  return packages;
}

const key = ({ name, version }) => `${name}@${version}`;
const RANK = { required: 0, optional: 1, excluded: 2 };

/** One scope per name@version; an entry needed at runtime anywhere wins over a dev-only copy. */
export function scopeMap(packages) {
  const map = new Map();
  for (const entry of packages) {
    const previous = map.get(key(entry));
    if (!previous || RANK[entry.scope] < RANK[previous]) map.set(key(entry), entry.scope);
  }
  return map;
}

const prefix = { cargo: "pkg:cargo/", npm: "pkg:npm/" };
const libraries = (bom, ecosystem) => (bom.components ?? []).filter((component) => component.purl?.startsWith(prefix[ecosystem]));

/**
 * Deterministic SBOM: no timestamp or serial number, a scope name instead of the scan path, npm scopes
 * from the lockfile, sorted components, and provenance properties.
 */
export function normalize(bom, scope, { lockfileSha256, sourceSha, toolVersion, scopes }) {
  if (bom?.bomFormat !== "CycloneDX") throw new Error("not a CycloneDX document");
  if (!SPEC_VERSIONS.includes(bom.specVersion)) throw new Error(`unsupported CycloneDX specVersion ${bom.specVersion}`);
  if (!Array.isArray(bom.components)) throw new Error("CycloneDX document without components");
  const copy = structuredClone(bom);
  delete copy.serialNumber;
  copy.metadata = {
    tools: copy.metadata?.tools,
    component: { "bom-ref": `akra-scope:${scope.id}`, type: "application", name: scope.id, version: sourceSha ?? "unknown" },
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
  for (const component of copy.components) {
    const mapped = scopes?.get(`${component.name}@${component.version}`);
    if (mapped && component.purl?.startsWith("pkg:npm/")) component.scope = mapped;
  }
  const order = (component) => `${component.purl ?? ""}\u0000${component["bom-ref"] ?? ""}\u0000${component.name ?? ""}`;
  copy.components.sort((left, right) => (order(left) < order(right) ? -1 : order(left) > order(right) ? 1 : 0));
  return copy;
}

/** Absolute local paths that must not appear in a published SBOM. */
export function leakedPaths(text, paths) {
  const found = paths.filter((path) => path && path.length > 1 && text.includes(path));
  // A JSON string value that starts with a user home path.
  if (/"(?:\/Users\/|\/home\/|[A-Za-z]:\\\\Users\\\\)/.test(text)) found.push("home directory");
  return found;
}

/** Lockfile packages missing from the SBOM, unexpected SBOM packages, and duplicate purls. */
export function coverage(bom, scope, expected, { rootPackage } = {}) {
  const found = libraries(bom, scope.ecosystem);
  const got = new Set(found.map(key));
  const want = new Set(expected.map(key));
  const missing = [...want].filter((entry) => !got.has(entry)).sort();
  const extra = [...got].filter((entry) => !want.has(entry) && entry !== rootPackage).sort();
  const seen = new Map();
  for (const component of found) seen.set(component.purl, (seen.get(component.purl) ?? 0) + 1);
  const duplicates = [...seen].filter(([, count]) => count > 1).map(([purl]) => purl).sort();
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
  const out = collector();
  const err = collector();
  const record = await runToolImpl(tool, binary, ["scan", `dir:${scanRoot}`, "-c", join(work, "syft.yaml"), "-q",
    "--source-name", scope.id, "--source-version", sourceSha ?? "unknown", "-o", "cyclonedx-json"],
  { stdout: out.stream, stderr: err.stream, cwd: work, env: syftEnvironment(join(work, "home")) });
  prefixLines(err.text(), `syft ${scope.id} stderr: `, write);
  if (record.execution !== "completed") return { result: { scope: scope.id, execution: record.execution, seconds: record.seconds, exitCode: record.exitCode } };
  let bom;
  try {
    const scopes = scope.ecosystem === "npm" ? scopeMap(expected) : null;
    bom = normalize(JSON.parse(out.text()), scope, { lockfileSha256: sha256(lockText), sourceSha, toolVersion: tool.version, scopes });
  } catch (error) {
    return { result: { ...failedScope(scope, `syft output is not a valid SBOM: ${error.message}`), seconds: record.seconds } };
  }
  const text = JSON.stringify(bom);
  const leaks = leakedPaths(text, [work, resolve(root), homedir()]);
  if (leaks.length) return { result: { ...failedScope(scope, `the SBOM contains local paths (${leaks.length})`), seconds: record.seconds } };
  let rootPackage;
  if (manifest && scope.ecosystem === "npm") {
    const pkg = JSON.parse(readFileSync(manifest, "utf8"));
    rootPackage = pkg.name && pkg.version ? `${pkg.name}@${pkg.version}` : undefined;
  }
  const checked = coverage(bom, scope, expected, { rootPackage });
  return {
    result: { scope: scope.id, execution: "completed", seconds: record.seconds, lockfile: scope.lockfile,
      lockfileSha256: sha256(lockText), ...checked, missing: checked.missing.length, extra: checked.extra.length,
      duplicates: checked.duplicates.length, samples: { missing: checked.missing.slice(0, 5), extra: checked.extra.slice(0, 5) } },
    bom,
  };
}

/** Generates one SBOM per trusted scope into <outDirectory> and returns a run record. */
export async function scan(policy, root, binary, outDirectory, { runToolImpl = runTool, write = (line) => console.log(line), sourceSha, scopes = SCOPES } = {}) {
  const tool = findTool(policy);
  const startedAt = new Date().toISOString();
  const work = mkdtempSync(join(tmpdir(), "akra-sbom-"));
  const results = [];
  try {
    writeFileSync(join(work, "syft.yaml"), SYFT_CONFIG);
    mkdirSync(join(work, "home"), { recursive: true });
    mkdirSync(outDirectory, { recursive: true });
    for (const scope of scopes) {
      const { result, bom } = await scanScope(policy, root, binary, scope, work, { runToolImpl, write, sourceSha });
      if (bom) writeFileSync(join(outDirectory, `${scope.id}.cdx.json`), JSON.stringify(bom, null, 2) + "\n");
      results.push(result);
    }
  } finally { rmSync(work, { recursive: true, force: true }); }
  const completed = results.every((result) => result.execution === "completed");
  const gaps = results.some((result) => result.missing || result.extra || result.duplicates);
  const missing = results.some((result) => result.missing);
  return {
    tool: tool.id, version: tool.version, mode: tool.mode, startedAt,
    execution: completed ? "completed" : "failed",
    findings: completed ? (gaps ? "present" : "none") : "unknown",
    // A source-lockfile inventory never claims runtime coverage of shipped artifacts.
    coverage: completed ? (missing ? "partial" : "source-inventory") : "unknown",
    publish: "not-attempted",
    seconds: results.reduce((total, result) => total + (result.seconds ?? 0), 0),
    scopes: results,
  };
}

// Synthetic fixtures. The SBOM must hold exactly the lockfile packages, with npm dev/optional scopes.
const FIXTURE_CARGO = [
  "version = 4", "",
  "[[package]]", 'name = "fixture-app"', 'version = "0.1.0"', 'dependencies = ["serde"]', "",
  "[[package]]", 'name = "serde"', 'version = "1.0.200"', 'source = "registry+https://github.com/rust-lang/crates.io-index"',
  'checksum = "ddc6f9cc94d67c0e21aaf7eda3a010fd3af78ebf6e096aa6e2e13c79749cce4f"', "",
  "[[package]]", 'name = "itoa"', 'version = "1.0.11"', 'source = "registry+https://github.com/rust-lang/crates.io-index"',
  'checksum = "49f1f14873335454500d59611f1cf4a4b0f786f9ac11f4312a78e4cf2566695b"', "",
].join("\n");
const FIXTURE_NPM = JSON.stringify({
  name: "fixture-desktop", version: "1.0.0", lockfileVersion: 3, requires: true,
  packages: {
    "": { name: "fixture-desktop", version: "1.0.0", dependencies: { "left-pad": "1.3.0" }, devDependencies: { "is-number": "7.0.0" } },
    "node_modules/left-pad": { version: "1.3.0", resolved: "https://registry.npmjs.org/left-pad/-/left-pad-1.3.0.tgz", license: "WTFPL" },
    "node_modules/is-number": { version: "7.0.0", resolved: "https://registry.npmjs.org/is-number/-/is-number-7.0.0.tgz", dev: true, license: "MIT" },
    "node_modules/fsevents": { version: "2.3.3", resolved: "https://registry.npmjs.org/fsevents/-/fsevents-2.3.3.tgz", optional: true, os: ["darwin"], license: "MIT" },
  },
}, null, 2);
const FIXTURE_SCOPES = [
  { id: "fixture-rust", ecosystem: "cargo", lockfile: "Cargo.lock", manifest: "Cargo.toml", describes: "fixture" },
  { id: "fixture-npm", ecosystem: "npm", lockfile: "web/package-lock.json", manifest: "web/package.json", describes: "fixture" },
];

/** Runs the pinned binary against the fixtures. Any miss, extra, leak, wrong scope or nondeterminism is a tool failure. */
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
    const names = (bom, ecosystem) => libraries(bom, ecosystem).map(key).sort();
    if (names(rust, "cargo").join() !== "itoa@1.0.11,serde@1.0.200") throw new Error(`self-test: cargo components ${names(rust, "cargo")}`);
    const scopeOf = (name) => libraries(npm, "npm").find((component) => component.name === name)?.scope;
    if (scopeOf("left-pad") !== "required" || scopeOf("is-number") !== "excluded" || scopeOf("fsevents") !== "optional") {
      throw new Error("self-test: npm dev/optional scopes are not kept");
    }
    const second = await run("second");
    if (second.files.join("\n") !== first.files.join("\n")) throw new Error("self-test: two runs gave different SBOMs");
    // A tampered SBOM (one component removed) must show as a coverage gap.
    const tampered = structuredClone(rust);
    tampered.components = tampered.components.filter((component) => component.name !== "serde");
    const gap = coverage(tampered, FIXTURE_SCOPES[0], cargoLockPackages(FIXTURE_CARGO));
    if (gap.missing.join() !== "serde@1.0.200") throw new Error("self-test: a removed component was not reported");
    return { components: { cargo: names(rust, "cargo").length, npm: names(npm, "npm").length }, deterministic: true, tamperDetected: true };
  } finally { rmSync(directory, { recursive: true, force: true }); }
}

const loadPolicy = (path = process.env.AKRA_CI_QUALITY_POLICY || DEFAULT_POLICY) => validatePolicy(JSON.parse(readFileSync(path, "utf8")));

export function summaryMarkdown(tool, record) {
  const rows = record.scopes.map((scope) => `| ${scope.scope} | ${scope.execution} | ${scope.components ?? "-"} / ${scope.expected ?? "-"} | ${scope.missing ?? "-"} | ${scope.extra ?? "-"} | ${scope.duplicates ?? "-"} | ${scope.unknownLicenses ?? "-"} |`);
  return [`### SBOM (Syft ${tool.version}, ${tool.mode}, source lockfiles)`, "",
    `- execution: ${record.execution}, findings: ${record.findings}, coverage: ${record.coverage}`,
    "- These are source-lockfile inventories, not runtime SBOMs of the shipped archives or npm packages.", "",
    "| scope | execution | components / lockfile | missing | extra | duplicate purls | no license |", "|---|---|---:|---:|---:|---:|---:|",
    ...rows, ""].join("\n");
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
    let sourceSha = null;
    try { sourceSha = execFileSync("git", ["-C", root, "rev-parse", "HEAD"], { encoding: "utf8" }).trim(); } catch { /* recorded as unknown */ }
    const record = { ...await scan(policy, root, join(resolve(binDirectory), "syft"), outDirectory, { sourceSha: sourceSha ?? undefined }),
      policyDigest: policyDigest(policy), commit: sourceSha, runId: process.env.GITHUB_RUN_ID, attempt: process.env.GITHUB_RUN_ATTEMPT };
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
