import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { linkSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";

import { PLATFORM_CONFIGS } from "../lib/platform.js";
import { buildBundleContract } from "../scripts/native-release/contract.mjs";
import { nativeBuildSbom } from "../scripts/native-build-sbom.mjs";

const source = { sourceSha: "a".repeat(40), lockDigest: "b".repeat(64), cargoVersion: "cargo 1.95.0" };
const registry = "registry+https://github.com/rust-lang/crates.io-index";
const cargoId = (directory, name) => `path+file://${directory}/${name}#0.1.0`;
const lines = (records) => records.map((record) => JSON.stringify(record)).join("\n");

function fixture(t, target) {
  const directory = mkdtempSync(path.join(os.tmpdir(), "akra-native-sbom-"));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  const contract = buildBundleContract("v1.2.3", target);
  const profileDir = path.join(directory, "target", target, "release");
  mkdirSync(profileDir, { recursive: true });
  const binary = path.join(profileDir, contract.binaryName);
  writeFileSync(binary, "packaged binary fixture");
  linkSync(binary, path.join(profileDir, "compiler-output"));

  const verified = {
    contract, archivePath: path.join(directory, `${contract.expectedRoot}.tar.gz`), digest: Buffer.alloc(32, 1),
    fileDigests: new Map([[contract.binaryName, createHash("sha256").update("packaged binary fixture").digest("hex")]]),
  };
  const root = cargoId(directory, "akra-ade");
  const targetLib = cargoId(directory, "target-runtime");
  const portable = `${registry}#portable@0.1.0`;
  const host = `${registry}#host-only@0.1.0`;
  const dev = `${registry}#dev-only@0.1.0`;
  const dependencies = (pairs) => pairs.map(([pkg, kind]) => ({ pkg, dep_kinds: [{ kind }] }));
  const pkg = (id, name, source, version = "0.1.0") => ({ id, name, source, version, license: "MIT OR Apache-2.0" });
  const metadata = {
    version: 1, workspace_members: [root, targetLib],
    packages: [pkg(root, "akra-ade", null, "1.2.3"), pkg(targetLib, "target-runtime", null),
      pkg(portable, "portable", registry), pkg(host, "host-only", registry), pkg(dev, "dev-only", registry)],
    resolve: { root, nodes: [
      { id: root, deps: dependencies([[targetLib, null], [host, "build"], [dev, "dev"]]) },
      { id: targetLib, deps: dependencies([[portable, null]]) },
      ...[portable, host, dev].map((id) => ({ id, deps: [] })),
    ] },
  };
  const artifact = (id, file, kind = "lib", features = []) => ({
    reason: "compiler-artifact", package_id: id, target: { kind: [kind] }, profile: { test: false },
    features, filenames: [file], executable: kind === "bin" ? file : null,
  });
  const portablePath = path.join(profileDir, "deps", "libportable.rlib");
  const records = [
    artifact(host, path.join(directory, "target", "release", "deps", "libhost.rlib")),
    { ...artifact(dev, path.join(profileDir, "deps", "libdev.rlib")), profile: { test: true } },
    artifact(targetLib, path.join(profileDir, "deps", "libtarget_runtime.rlib"), "lib", ["target-default"]),
    artifact(portable, portablePath, "lib", ["fast"]), artifact(portable, portablePath, "lib", ["alloc", "fast"]),
    artifact(root, binary, "bin"), { reason: "build-finished", success: true },
  ];
  return { verified, records, metadata, directory, binary };
}

test("native SBOM ties the target Cargo build graph to the verified archive for all release targets", (t) => {
  for (const { targetTriple } of PLATFORM_CONFIGS) {
    const { verified, records, metadata, directory } = fixture(t, targetTriple);
    const bom = nativeBuildSbom(verified, lines(records), metadata, source);
    assert.match(bom.serialNumber, /^urn:uuid:[a-f0-9]{8}-[a-f0-9]{4}-8[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/);
    assert.equal(bom.metadata.component.hashes[0].content, verified.digest.toString("hex"));
    assert.ok(bom.metadata.properties.some(({ name, value }) => name === "akra:target" && value === targetTriple));
    assert.equal(bom.metadata.properties.find(({ name }) => name === "akra:binary-sha256").value,
      verified.fileDigests.get(verified.contract.binaryName));
    assert.deepEqual(bom.components.map(({ name }) => name), ["portable", "target-runtime"]);
    assert.deepEqual(bom.components[0].properties.map(({ value }) => value), ["alloc", "fast"]);
    assert.deepEqual(bom.dependencies.map(({ dependsOn }) => dependsOn), [
      ["pkg:cargo/target-runtime@0.1.0"], [], ["pkg:cargo/portable@0.1.0"],
    ]);
    assert.equal(bom.compositions[0].aggregate, "incomplete");
    assert.ok(!JSON.stringify(bom).includes(directory));
    const reordered = [...records.slice(0, -1).reverse(), records.at(-1)];
    assert.deepEqual(nativeBuildSbom(verified, lines(reordered), metadata, source), bom);
    const anotherArchive = { ...verified, digest: Buffer.alloc(32, 2) };
    assert.notEqual(nativeBuildSbom(anotherArchive, lines(records), metadata, source).serialNumber, bom.serialNumber);
  }
});

test("native SBOM rejects failed builds, inconsistent graphs and stale binary bytes", (t) => {
  const { verified, records, metadata, binary } = fixture(t, "x86_64-unknown-linux-gnu");
  const failed = [...records.slice(0, -1), { reason: "build-finished", success: false }];
  assert.throws(() => nativeBuildSbom(verified, lines(failed), metadata, source), /successful Cargo build/);
  assert.throws(() => nativeBuildSbom(verified, lines(records), metadata, { ...source, lockDigest: "bad" }), /lockfile/);
  const graph = structuredClone(metadata);
  graph.resolve.nodes[0].deps = [];
  assert.throws(() => nativeBuildSbom(verified, lines(records), graph, source), /normal dependency graph/);
  writeFileSync(binary, "modified binary");
  assert.throws(() => nativeBuildSbom(verified, lines(records), metadata, source), /verified archive and target/);
});
