#!/usr/bin/env node

import { spawnSync } from "node:child_process";
import { X509Certificate } from "node:crypto";
import {
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { pathToFileURL } from "node:url";

import { PLATFORM_CONFIGS } from "../lib/platform.js";
import { windowsNpmInvocation } from "./publish-package.mjs";

const REGISTRY = "https://registry.npmjs.org";
const PACKAGE_NAME = "@refinedstone/akra";
const REPOSITORY = "https://github.com/RefinedStone/akra-desktop";
const WORKFLOW = ".github/workflows/release-native-assets.yml";
const PUBLISH = "https://github.com/npm/attestation/tree/main/specs/publish/v0.1";
const PROVENANCE = "https://slsa.dev/provenance/v1";
const GITHUB_BUILD = "https://slsa-framework.github.io/github-actions-buildtypes/workflow/v1";
const GITHUB_OIDC = "https://token.actions.githubusercontent.com";
const FULCIO_OID_PREFIX = "2b0601040183bf3001"; // 1.3.6.1.4.1.57264.1
const TAG = /^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$/;

function derElements(bytes) {
  const fields = [];
  for (let offset = 0; offset < bytes.length;) {
    const tag = bytes[offset++];
    let size = bytes[offset++];
    if ((tag & 0x1f) === 0x1f || size === undefined) {
      throw new Error("invalid signing certificate field");
    }
    if (size >= 128) {
      const width = size & 0x7f;
      if (width < 1 || width > 4 || offset + width > bytes.length) {
        throw new Error("invalid signing certificate field length");
      }
      size = bytes.readUIntBE(offset, width);
      offset += width;
    }
    if (offset + size > bytes.length) {
      throw new Error("truncated signing certificate field");
    }
    fields.push({ tag, value: bytes.subarray(offset, offset + size) });
    offset += size;
  }
  return fields;
}

function fulcioClaims(certificate) {
  // The verified certificate's TBSCertificate contains an explicit [3] Extensions sequence.
  const [outer] = derElements(certificate.raw);
  const [tbs] = derElements(outer.value);
  const extensions = derElements(tbs.value).find(({ tag }) => tag === 0xa3);
  if (!extensions) {
    return new Map();
  }
  const [sequence] = derElements(extensions.value);
  return new Map(derElements(sequence.value).flatMap(({ value }) => {
    const [oid, ...rest] = derElements(value);
    const id = oid.value.toString("hex");
    const wrapped = rest.at(-1);
    if (oid.tag !== 6 || !id.startsWith(FULCIO_OID_PREFIX) || wrapped?.tag !== 4) {
      return [];
    }
    // Older Fulcio OIDs stored unwrapped values. Read only the current UTF8String claims.
    if (!["08", "0b", "0d"].includes(id.slice(FULCIO_OID_PREFIX.length))) {
      return [];
    }
    const [claim, extra] = derElements(wrapped.value);
    return claim?.tag === 12 && !extra ? [[id, claim.value.toString("utf8")]] : [];
  }));
}

function readAttestation(bundles, predicateType, subject, sha512) {
  const matches = bundles.filter((entry) => entry.predicateType === predicateType);
  if (matches.length !== 1) {
    throw new Error(`expected one verified ${predicateType} attestation, found ${matches.length}`);
  }
  const bundle = matches[0].bundle;
  const payload = bundle?.dsseEnvelope?.payload;
  if (typeof payload !== "string") {
    throw new Error(`verified ${predicateType} statement has no payload`);
  }
  const statement = JSON.parse(Buffer.from(payload, "base64").toString("utf8"));
  if (
    statement.predicateType !== predicateType ||
    statement.subject?.length !== 1 ||
    statement.subject[0].name !== subject ||
    statement.subject[0].digest?.sha512 !== sha512
  ) {
    throw new Error(`verified ${predicateType} subject does not match the installed tarball`);
  }
  return { bundle, statement };
}

export function requireNpmReleaseProvenance(audit, installed, expected) {
  const { packageName, version, repository, workflow, ref, commit } = expected;
  if (
    !Array.isArray(audit.invalid) ||
    !Array.isArray(audit.missing) ||
    !Array.isArray(audit.verified)
  ) {
    throw new Error("npm audit signatures did not return attestation results");
  }
  if (audit.invalid.length || audit.missing.length) {
    throw new Error("npm reported invalid or missing signatures or attestations");
  }
  const entries = audit.verified.filter(
    (entry) => entry.name === packageName && entry.version === version,
  );
  if (entries.length !== 1 || !Array.isArray(entries[0].attestationBundles)) {
    throw new Error("npm found no verified provenance for the exact package version");
  }
  if (entries[0].registry !== REGISTRY && entries[0].registry !== `${REGISTRY}/`) {
    throw new Error("npm returned verification results from a different registry");
  }
  if (installed?.version !== version || !/^sha512-[A-Za-z0-9+/]{86}==$/.test(installed.integrity)) {
    throw new Error("package lock has no SHA-512 integrity for the exact installed version");
  }

  const subject = `pkg:npm/${packageName.replace(/^@/, "%40")}@${version}`;
  const sha512 = Buffer.from(installed.integrity.slice("sha512-".length), "base64").toString("hex");
  const bundles = entries[0].attestationBundles;
  const { bundle, statement } = readAttestation(bundles, PROVENANCE, subject, sha512);
  readAttestation(bundles, PUBLISH, subject, sha512);

  const build = statement.predicate?.buildDefinition;
  const source = build?.externalParameters?.workflow;
  if (
    build?.buildType !== GITHUB_BUILD ||
    build.internalParameters?.github?.event_name !== "push" ||
    source?.repository !== repository ||
    source?.path !== workflow ||
    source?.ref !== ref
  ) {
    throw new Error("signed GitHub repository, push event, workflow or ref does not match");
  }
  const dependencies = build.resolvedDependencies?.filter(
    (dependency) => dependency.uri === `git+${repository}@${ref}`,
  );
  if (dependencies?.length !== 1 || dependencies[0].digest?.gitCommit !== commit) {
    throw new Error("signed GitHub source commit does not match");
  }
  const material = bundle.verificationMaterial;
  const certificate = material?.certificate?.rawBytes ??
    material?.x509CertificateChain?.certificates?.[0]?.rawBytes;
  if (typeof certificate !== "string") {
    throw new Error("verified provenance has no signing certificate");
  }
  const signer = new X509Certificate(Buffer.from(certificate, "base64"));
  if (signer.subjectAltName !== `URI:${repository}/${workflow}@${ref}`) {
    throw new Error("verified certificate has a different signing workflow or ref");
  }
  const claims = fulcioClaims(signer);
  if (
    claims.get(`${FULCIO_OID_PREFIX}08`) !== GITHUB_OIDC ||
    claims.get(`${FULCIO_OID_PREFIX}0b`) !== "github-hosted" ||
    claims.get(`${FULCIO_OID_PREFIX}0d`) !== commit
  ) {
    throw new Error("verified certificate has a different OIDC issuer, runner environment or source commit");
  }
  return installed.integrity;
}

function runNpm(args, cwd) {
  const env = Object.fromEntries(
    Object.entries(process.env).filter(([key]) => {
      const name = key.toUpperCase();
      return !name.startsWith("NPM_CONFIG_") &&
        !["GITHUB_TOKEN", "GH_TOKEN", "NODE_AUTH_TOKEN", "NODE_OPTIONS", "NPM_EXECPATH", "NPM_TOKEN"].includes(name);
    }),
  );
  Object.assign(env, {
    NPM_CONFIG_CACHE: join(cwd, "cache"),
    NPM_CONFIG_FETCH_RETRIES: "0",
    NPM_CONFIG_FETCH_TIMEOUT: "12000",
    NPM_CONFIG_GLOBALCONFIG: join(cwd, "global.npmrc"),
    NPM_CONFIG_REGISTRY: REGISTRY,
    NPM_CONFIG_UPDATE_NOTIFIER: "false",
    NPM_CONFIG_USERCONFIG: join(cwd, "user.npmrc"),
  });
  const invocation = process.platform === "win32"
    ? windowsNpmInvocation(args)
    : { executable: "npm", args };
  const result = spawnSync(invocation.executable, invocation.args, {
    cwd, env, encoding: "utf8", timeout: 35000, maxBuffer: 4 * 1024 * 1024,
  });
  const operation = args[0] === "audit" ? "npm audit signatures" : "npm install";
  if (result.error) {
    throw new Error(`${operation} failed to run (${result.error.code})`);
  }
  if (result.status !== 0) {
    throw new Error(`${operation} failed (exit ${result.status ?? result.signal})`);
  }
  return result.stdout;
}

export function verifyPublishedNpmVersion(expected) {
  const { packageName, version, os, cpu } = expected;
  const cwd = mkdtempSync(join(tmpdir(), "akra-npm-provenance-"));
  // npm honors cross-platform overrides for optional dependencies.
  const dependencyType = os && cpu ? "optionalDependencies" : "dependencies";
  const installOptions = dependencyType === "optionalDependencies"
    ? ["--include=optional", `--os=${os}`, `--cpu=${cpu}`]
    : ["--omit=optional"];
  const manifest = {
    name: "akra-provenance-check",
    private: true,
    [dependencyType]: { [packageName]: version },
  };
  try {
    writeFileSync(join(cwd, "package.json"), JSON.stringify(manifest));
    writeFileSync(join(cwd, "user.npmrc"), "");
    writeFileSync(join(cwd, "global.npmrc"), "");
    runNpm([
      "install", "--ignore-scripts", "--no-audit", "--no-fund",
      ...installOptions,
    ], cwd);
    const lock = JSON.parse(readFileSync(join(cwd, "package-lock.json"), "utf8"));
    const audit = JSON.parse(runNpm([
      "audit", "signatures", "--json", "--include-attestations", ...installOptions,
    ], cwd));
    return requireNpmReleaseProvenance(audit, lock.packages?.[`node_modules/${packageName}`], expected);
  } finally {
    rmSync(cwd, { recursive: true, force: true });
  }
}

function main(argv) {
  const { values: { tag, commit } } = parseArgs({
    args: argv,
    options: { tag: { type: "string" }, commit: { type: "string" } },
  });
  if (!TAG.test(tag) || !/^[0-9a-f]{40}$/.test(commit)) {
    throw new Error("usage: node npm/scripts/verify-npm-release-provenance.mjs --tag vX.Y.Z --commit <40 lowercase hex digits>");
  }
  const version = tag.slice(1);
  const releases = [
    { version },
    ...PLATFORM_CONFIGS.map(({ packageVersionSuffix, os, cpu }) => ({
      version: `${version}-${packageVersionSuffix}`, os, cpu,
    })),
  ];
  const source = { packageName: PACKAGE_NAME, repository: REPOSITORY, workflow: WORKFLOW, ref: `refs/tags/${tag}`, commit };
  for (const release of releases) {
    const spec = `${PACKAGE_NAME}@${release.version}`;
    try {
      const integrity = verifyPublishedNpmVersion({ ...source, ...release });
      console.log(`${spec} verified ${integrity} ${source.ref} ${commit}`);
    } catch (error) {
      console.error(`${spec} failed: ${error.message}`);
      process.exitCode = 1;
    }
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
