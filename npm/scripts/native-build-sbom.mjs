import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { appendFileSync, mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

import { cleanupVerifiedReleaseAssets, findAndVerifyArchive } from "./native-release/archives.mjs";
import { readBoundedRegularFile, sha256File } from "./native-release/files.mjs";

const sha256 = /^[a-f0-9]{64}$/;
const cratesIo = "registry+https://github.com/rust-lang/crates.io-index";
const property = (name, value) => ({ name: `akra:${name}`, value });

function reportSerialNumber(digest, sourceSha) {
  // RFC 9562 UUIDv8 leaves the remaining bits available for a SHA-256-based name.
  const id = createHash("sha256").update("akra-native-build-sbom-v1\0").update(sourceSha).update(digest).digest();
  id[6] = (id[6] & 0x0f) | 0x80;
  id[8] = (id[8] & 0x3f) | 0x80;
  const hex = id.toString("hex", 0, 16);
  return `urn:uuid:${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

function cargoComponent(pkg, type) {
  if (!/^[A-Za-z0-9_-]+$/.test(pkg.name) || !/^[0-9][A-Za-z0-9.+-]*$/.test(pkg.version) ||
      (pkg.source !== null && pkg.source !== cratesIo)) {
    throw new Error("Cargo component has an unsupported identity or registry");
  }
  const purl = `pkg:cargo/${pkg.name}@${pkg.version}`;
  const result = { type, name: pkg.name, version: pkg.version, purl, "bom-ref": purl };
  if (pkg.license) result.licenses = [{ expression: pkg.license }];
  return result;
}

export function nativeBuildSbom(verified, compilerMessages, metadata, { sourceSha, lockDigest, cargoVersion }) {
  const { contract, digest, fileDigests, archivePath } = verified;
  const binaryDigest = fileDigests.get(contract.binaryName);
  if (!/^[a-f0-9]{40}$/.test(sourceSha ?? "") || !sha256.test(lockDigest ?? "") ||
      !sha256.test(binaryDigest ?? "") || contract.profile !== "release") {
    throw new Error("Native SBOM requires a verified release binary, source commit and lockfile digest");
  }
  const messages = compilerMessages.split(/\r?\n/).filter((line) => line.startsWith("{")).map(JSON.parse);
  if (messages.at(-1)?.reason !== "build-finished" || messages.at(-1).success !== true) {
    throw new Error("Native SBOM requires a successful Cargo build record");
  }
  const packages = new Map(metadata.packages.map((pkg) => [pkg.id, pkg]));
  const nodes = new Map(metadata.resolve.nodes.map((node) => [node.id, node.deps]));
  const rootId = metadata.resolve.root;
  const pkg = packages.get(rootId);
  if (metadata.version !== 1 || pkg?.name !== contract.name || pkg.version !== contract.version ||
      !metadata.workspace_members.includes(rootId)) {
    throw new Error("Cargo metadata does not match the release package");
  }

  const artifacts = messages.filter((row) => row.reason === "compiler-artifact" && row.profile?.test === false);
  const binaries = artifacts.filter((row) => row.package_id === rootId && row.target.kind.includes("bin") &&
    row.executable && path.basename(row.executable) === contract.binaryName);
  if (binaries.length !== 1) throw new Error("Expected one Cargo artifact for the packaged binary");
  const binary = binaries[0];
  const profileDirectory = path.dirname(path.resolve(binary.executable));
  if (path.basename(profileDirectory) !== contract.profile ||
      path.basename(path.dirname(profileDirectory)) !== contract.targetTriple ||
      sha256File(binary.executable, { allowHardLinks: true }).toString("hex") !== binaryDigest) {
    throw new Error("Cargo binary does not match the verified archive and target");
  }

  // Host build scripts and proc macros use a different directory even on the target's native OS.
  const targetDeps = path.join(profileDirectory, "deps");
  const compiledFeatures = new Map([[rootId, new Set(binary.features)]]);
  for (const artifact of artifacts) {
    if (artifact.package_id === rootId || !artifact.filenames.some((file) =>
      file.endsWith(".rlib") && path.dirname(path.resolve(file)) === targetDeps)) continue;
    const features = compiledFeatures.get(artifact.package_id) ?? new Set();
    artifact.features.forEach((feature) => features.add(feature));
    compiledFeatures.set(artifact.package_id, features);
  }
  if (compiledFeatures.size === 1) throw new Error("Cargo recorded no target libraries");

  const graph = new Map();
  for (const packageId of compiledFeatures.keys()) {
    if (!packages.has(packageId) || !nodes.has(packageId)) {
      throw new Error("A target library is missing from the locked Cargo graph");
    }
    const dependencies = nodes.get(packageId).filter(({ pkg, dep_kinds }) =>
      compiledFeatures.has(pkg) && dep_kinds.some(({ kind }) => kind === null));
    graph.set(packageId, [...new Set(dependencies.map(({ pkg }) => pkg))]);
  }
  const reachable = new Set([rootId]);
  const pending = [rootId];
  for (const packageId of pending) {
    for (const dependency of graph.get(packageId)) {
      if (reachable.has(dependency)) continue;
      reachable.add(dependency);
      pending.push(dependency);
    }
  }
  if (reachable.size !== graph.size) throw new Error("Cargo target libraries do not match the normal dependency graph");

  const componentsById = new Map();
  for (const [packageId, features] of compiledFeatures) {
    const component = cargoComponent(packages.get(packageId), packageId === rootId ? "application" : "library");
    component.properties = [...features].sort().map((feature) => property("cargo-feature", feature));
    componentsById.set(packageId, component);
  }
  const refs = new Map([...componentsById].map(([id, component]) => [id, component["bom-ref"]]));
  if (new Set(refs.values()).size !== refs.size) throw new Error("Cargo component identifiers are ambiguous");
  const root = componentsById.get(rootId);
  root.hashes = [{ alg: "SHA-256", content: digest.toString("hex") }];
  const byRef = (a, b) => a < b ? -1 : a > b ? 1 : 0;
  const components = [...componentsById.values()].filter((component) => component !== root)
    .sort((left, right) => byRef(left["bom-ref"], right["bom-ref"]));
  const dependencies = [...graph].map(([id, ids]) => ({
    ref: refs.get(id), dependsOn: ids.map((dependency) => refs.get(dependency)).sort(),
  })).sort((left, right) => byRef(left.ref, right.ref));

  return {
    bomFormat: "CycloneDX", specVersion: "1.6", version: 1,
    serialNumber: reportSerialNumber(digest, sourceSha),
    metadata: {
      component: root,
      properties: [
        property("inventory", "cargo-target-build-graph"),
        property("archive", path.basename(archivePath)),
        property("binary-sha256", binaryDigest),
        property("source-tag", contract.releaseTag),
        property("source-sha", sourceSha),
        property("target", contract.targetTriple),
        property("profile", contract.profile),
        property("cargo-lock-sha256", lockDigest),
        property("cargo-version", cargoVersion),
      ],
    },
    components,
    dependencies,
    // Compiled Rust libraries are observable. Linker elimination, bundled C code and OS libraries are not.
    compositions: [{ aggregate: "incomplete", assemblies: [root["bom-ref"]] }],
  };
}

async function main(env) {
  const { GITHUB_SHA: sourceSha, GITHUB_REF_NAME: tag, RELEASE_TARGET: target,
    RELEASE_ARCHIVE: archive, RELEASE_CARGO_MESSAGES: messagesPath, RELEASE_SBOM_DIRECTORY: output } = env;
  if (!/^v[0-9][0-9A-Za-z.+-]*$/.test(tag ?? "") || !/^[a-f0-9]{40}$/.test(sourceSha ?? "") ||
      !target || !archive || !messagesPath || !output) throw new Error("Missing native SBOM release inputs");
  const git = (args) => execFileSync("git", args, { timeout: 5_000 });
  if (git(["rev-parse", "HEAD"]).toString().trim() !== sourceSha) throw new Error("The release checkout changed");
  const hash = (bytes) => createHash("sha256").update(bytes).digest("hex");
  const lockObject = git(["rev-parse", `${sourceSha}:Cargo.lock`]).toString().trim();
  if (git(["hash-object", "--path=Cargo.lock", "Cargo.lock"]).toString().trim() !== lockObject) {
    throw new Error("Cargo.lock does not match the release commit");
  }
  const lockDigest = hash(git(["show", `${sourceSha}:Cargo.lock`]));
  const checked = await findAndVerifyArchive(path.dirname(path.resolve(archive)), tag, target);
  try {
    if (path.resolve(archive) !== checked.archivePath) throw new Error("Unexpected native SBOM archive name");
    const cargo = (args) => execFileSync("cargo", args, {
      encoding: "utf8", timeout: 45_000, maxBuffer: 32 * 1024 * 1024,
    });
    const metadata = JSON.parse(cargo(["metadata", "--locked", "--format-version", "1", "--filter-platform", target]));
    const messages = readBoundedRegularFile(messagesPath, "Cargo build messages", 32 * 1024 * 1024).toString("utf8");
    const sbom = nativeBuildSbom(checked, messages, metadata, {
      sourceSha, lockDigest, cargoVersion: cargo(["--version"]).trim(),
    });
    mkdirSync(output, { recursive: true });
    const destination = path.resolve(output, `${checked.expectedRoot}.cdx.json`);
    if (/[\r\n]/.test(destination)) throw new Error("The native SBOM output path contains a newline");
    writeFileSync(destination, `${JSON.stringify(sbom, null, 2)}\n`, { flag: "wx" });
    if (env.GITHUB_OUTPUT) {
      appendFileSync(env.GITHUB_OUTPUT, [
        `sbom_path=${destination}`,
        `subject_name=${path.basename(checked.archivePath)}`,
        `subject_digest=sha256:${checked.digest.toString("hex")}`,
        "",
      ].join("\n"));
    }
    console.log(`Native SBOM recorded ${sbom.components.length} Cargo target libraries for ${target}`);
  } finally {
    cleanupVerifiedReleaseAssets(new Map([[target, checked]]));
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  main(process.env).catch((error) => {
    console.error(error.message);
    process.exitCode = 1;
  });
}
