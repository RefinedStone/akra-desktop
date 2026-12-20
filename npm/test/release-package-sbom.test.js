import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";

import { PLATFORM_CONFIGS } from "../lib/platform.js";
import { publishMain } from "../scripts/publish-package.mjs";
import { releasePackageSbom, writeReleasePackageSbom } from "../scripts/release-package-sbom.mjs";

const name = "@refinedstone/akra";
const version = "1.2.3";
const source = { sourceTag: `v${version}`, sourceSha: "a".repeat(40) };
const optionalDependencies = Object.fromEntries(PLATFORM_CONFIGS.map((config) =>
  [config.packageAlias, `npm:${name}@${version}-${config.packageVersionSuffix}`]));

function createArchive(t, manifest) {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), "akra-npm-sbom-test-"));
  t.after(() => fs.rmSync(directory, { recursive: true, force: true }));
  fs.mkdirSync(path.join(directory, "package"));
  fs.writeFileSync(path.join(directory, "package", "package.json"), JSON.stringify(manifest));
  const archive = path.join(directory, "refinedstone-akra-fixture.tgz");
  execFileSync("tar", ["-czf", archive, "-C", directory, "package"]);
  const bytes = fs.readFileSync(archive);
  return {
    archive, directory, bytes,
    context: { ...source, version: manifest.version, integrity: `sha512-${createHash("sha512").update(bytes).digest("base64")}` },
  };
}

test("npm SBOM binds the wrapper's three declared aliases to its exact archive bytes", (t) => {
  const { archive, context, bytes, directory } = createArchive(t, {
    name, version, optionalDependencies, license: "SEE LICENSE IN LICENSE",
  });
  const bom = releasePackageSbom(archive, context);
  assert.match(bom.serialNumber, /^urn:uuid:[a-f0-9]{8}-[a-f0-9]{4}-8[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/);
  assert.notEqual(releasePackageSbom(archive, { ...context, sourceSha: "b".repeat(40) }).serialNumber, bom.serialNumber);
  const root = bom.metadata.component;
  assert.equal(root.hashes[0].content, createHash("sha256").update(bytes).digest("hex"));
  assert.equal(root.hashes[1].content, createHash("sha512").update(bytes).digest("hex"));
  assert.equal(root.licenses[0].license.name, "SEE LICENSE IN LICENSE");
  assert.deepEqual(bom.components.map((entry) => entry.properties[0].value), Object.keys(optionalDependencies));
  assert.ok(bom.components.every((entry) => entry.scope === "optional"));
  assert.deepEqual(bom.dependencies, [{ ref: root["bom-ref"], dependsOn: bom.components.map((entry) => entry.purl) }]);
  assert.equal(bom.compositions[0].aggregate, "incomplete");
  assert.ok(!JSON.stringify(bom).includes(directory));

  const output = path.join(directory, "sboms");
  writeReleasePackageSbom(archive, output, context);
  const first = fs.readFileSync(path.join(output, `akra-${version}.cdx.json`), "utf8");
  writeReleasePackageSbom(archive, output, context);
  assert.equal(fs.readFileSync(path.join(output, `akra-${version}.cdx.json`), "utf8"), first);
  assert.deepEqual(JSON.parse(first), bom);
  assert.deepEqual(fs.readdirSync(output), [`akra-${version}.cdx.json`]);
});

test("each packaged platform records its target and an empty declared npm dependency list", (t) => {
  for (const config of PLATFORM_CONFIGS) {
    const { archive, context } = createArchive(t, {
      name, version: `${version}-${config.packageVersionSuffix}`, os: [config.os], cpu: [config.cpu],
    });
    const bom = releasePackageSbom(archive, context);
    assert.deepEqual(bom.components, []);
    assert.deepEqual(bom.dependencies[0].dependsOn, []);
    assert.equal(bom.metadata.properties.find(({ name }) => name === "akra:target").value, config.targetTriple);
  }
});

test("mismatched bytes, release identity, packed platform and aliases cannot produce an SBOM", (t) => {
  const linux = createArchive(t, { name, version: `${version}-linux-x64`, os: ["linux"], cpu: ["x64"] });
  assert.throws(() => releasePackageSbom(linux.archive, { ...linux.context, sourceSha: "123" }), /source commit/);
  assert.throws(() => releasePackageSbom(linux.archive, { ...linux.context, sourceTag: "v1.2.4" }), /release tag/);
  assert.throws(() => releasePackageSbom(linux.archive, { ...linux.context, version: `${version}-win32-x64` }), /expected package/);
  fs.appendFileSync(linux.archive, "changed bytes");
  assert.throws(() => releasePackageSbom(linux.archive, linux.context), /npm pack integrity/);

  const wrongPlatform = createArchive(t, { name, version: `${version}-linux-x64`, os: ["linux"], cpu: ["arm64"] });
  assert.throws(() => releasePackageSbom(wrongPlatform.archive, wrongPlatform.context), /expected platform/);
  const wrongAliases = createArchive(t, { name, version, optionalDependencies: { ...optionalDependencies,
    "@refinedstone/akra-linux-x64": `npm:${name}@${version}-win32-x64`,
  } });
  assert.throws(() => releasePackageSbom(wrongAliases.archive, wrongAliases.context), /optional platform dependencies/);
});

test("the publisher records the archive it sends to npm", (t) => {
  const fixture = createArchive(t, { name, version, optionalDependencies });
  const { archive, context, directory } = fixture;
  const output = path.join(directory, "sboms");
  for (const [key, value] of Object.entries({
    GITHUB_REF_NAME: context.sourceTag,
    GITHUB_SHA: context.sourceSha,
    GITHUB_ACTIONS: "true",
    ACTIONS_ID_TOKEN_REQUEST_URL: "https://oidc.actions.invalid/token",
    ACTIONS_ID_TOKEN_REQUEST_TOKEN: "fixture-request",
  })) {
    const before = process.env[key];
    process.env[key] = value;
    t.after(() => {
      if (before === undefined) delete process.env[key];
      else process.env[key] = before;
    });
  }
  let published = false;
  let latest = null;
  const ok = (value) => ({ status: 0, stdout: JSON.stringify(value) });
  const run = (args) => {
    if (args[0] === "pack") {
      const filename = path.basename(archive);
      const destination = args[args.indexOf("--pack-destination") + 1];
      fs.copyFileSync(archive, path.join(destination, filename));
      return ok([{ filename, integrity: context.integrity }]);
    }
    if (args[0] === "publish") {
      const bom = JSON.parse(fs.readFileSync(path.join(output, `akra-${version}.cdx.json`), "utf8"));
      assert.equal(bom.metadata.component.hashes[0].content,
        createHash("sha256").update(fs.readFileSync(args[1])).digest("hex"));
      published = true;
      return ok(null);
    }
    if (args[0] === "dist-tag") {
      latest = version;
      return ok(null);
    }
    if (args[2] === "dist.integrity") return published ? ok(context.integrity) : { status: 1, stderr: "E404" };
    if (args[2] === "versions") return ok(published ? [version] : []);
    assert.equal(args[2], "dist-tags.latest");
    return ok(latest);
  };
  const status = publishMain(["--package-dir", path.join(directory, "package"), "--expected-version", version,
    "--tag", "latest", "--sbom-dir", output], run);
  assert.equal(status, 0);
  assert.ok(published);
  assert.equal(latest, version);
});
