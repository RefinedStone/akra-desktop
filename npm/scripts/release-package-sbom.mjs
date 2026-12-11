import { execFileSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";

import { PLATFORM_CONFIGS } from "../lib/platform.js";
import { cyclonedxSerialNumber } from "./native-release/cyclonedx.mjs";

const packageName = "@refinedstone/akra";
const stableTag = /^v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;

function component(version, type) {
  const purl = `pkg:npm/%40refinedstone/akra@${version}`;
  return { type, group: "@refinedstone", name: "akra", version, purl, "bom-ref": purl };
}

export function releasePackageSbom(archive, { integrity, version, sourceTag, sourceSha }) {
  if (!stableTag.test(sourceTag ?? "") || !/^[0-9a-f]{40}$/.test(sourceSha ?? "")) {
    throw new Error("npm SBOM requires the release tag and its full source commit");
  }
  const releaseVersion = sourceTag.slice(1);
  const platform = PLATFORM_CONFIGS.find(({ packageVersionSuffix }) =>
    version === `${releaseVersion}-${packageVersionSuffix}`);
  const wrapper = version === releaseVersion;
  if (!wrapper && !platform) throw new Error("npm SBOM version does not match the release tag");

  const archiveName = path.basename(archive);
  if (!/^[A-Za-z0-9._-]+\.tgz$/.test(archiveName)) throw new Error("invalid npm archive name");
  const bytes = readFileSync(archive);
  const sha512 = createHash("sha512").update(bytes).digest();
  if (integrity !== `sha512-${sha512.toString("base64")}`) {
    throw new Error("npm archive bytes do not match npm pack integrity");
  }

  // Read the manifest from the packed bytes without extracting any archive paths to disk.
  const raw = execFileSync("tar", ["-xOf", path.resolve(archive), "package/package.json"], {
    encoding: "utf8", timeout: 15_000, maxBuffer: 256 * 1024,
    env: { PATH: process.env.PATH, SystemRoot: process.env.SystemRoot },
  });
  const manifest = JSON.parse(raw);
  if (manifest?.name !== packageName || manifest.version !== version) {
    throw new Error("packed npm manifest does not match the expected package");
  }

  const declared = manifest.optionalDependencies ?? {};
  const optional = wrapper ? PLATFORM_CONFIGS : [];
  if (Object.keys(declared).length !== optional.length || optional.some((config) =>
    declared[config.packageAlias] !== `npm:${packageName}@${releaseVersion}-${config.packageVersionSuffix}`)) {
    throw new Error("packed npm manifest has unexpected optional platform dependencies");
  }
  if (Object.keys(manifest.dependencies ?? {}).length) {
    throw new Error("packed npm manifest has unsupported required dependencies");
  }
  if (platform && (manifest.os?.length !== 1 || manifest.os[0] !== platform.os ||
                   manifest.cpu?.length !== 1 || manifest.cpu[0] !== platform.cpu)) {
    throw new Error("packed npm manifest does not match the expected platform");
  }

  const root = component(version, "application");
  if (manifest.license === "SEE LICENSE IN LICENSE") {
    root.licenses = [{ license: { name: manifest.license } }];
  }
  const sha256 = createHash("sha256").update(bytes).digest("hex");
  root.hashes = [
    { alg: "SHA-256", content: sha256 },
    { alg: "SHA-512", content: sha512.toString("hex") },
  ];
  const components = optional.map(({ packageVersionSuffix, packageAlias, targetTriple }) => ({
    ...component(`${releaseVersion}-${packageVersionSuffix}`, "library"), scope: "optional",
    properties: [
      { name: "akra:npm-alias", value: packageAlias },
      { name: "akra:target", value: targetTriple },
    ],
  }));
  return {
    bomFormat: "CycloneDX", specVersion: "1.6", version: 1,
    serialNumber: cyclonedxSerialNumber("akra-release-package-sbom-v1", sourceSha, sha256),
    metadata: {
      component: root,
      properties: [
        { name: "akra:inventory", value: "packed-npm-manifest" },
        { name: "akra:archive", value: archiveName },
        { name: "akra:source-tag", value: sourceTag },
        { name: "akra:source-sha", value: sourceSha },
        { name: "akra:target", value: platform?.targetTriple ?? "npm-wrapper" },
      ],
    },
    components,
    dependencies: [{ ref: root["bom-ref"], dependsOn: components.map((entry) => entry["bom-ref"]) }],
    compositions: [{ aggregate: "incomplete", assemblies: [root["bom-ref"]] }],
  };
}

export function writeReleasePackageSbom(archive, directory, context) {
  const document = releasePackageSbom(archive, context);
  const output = path.join(directory, `akra-${context.version}.cdx.json`);
  const temporary = `${output}.${randomUUID()}.tmp`;
  mkdirSync(directory, { recursive: true });
  try {
    writeFileSync(temporary, `${JSON.stringify(document, null, 2)}\n`, { flag: "wx" });
    renameSync(temporary, output);
  } finally {
    rmSync(temporary, { force: true });
  }
}
