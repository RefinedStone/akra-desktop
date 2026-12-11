import assert from "node:assert/strict";
import { X509Certificate } from "node:crypto";
import { readFileSync } from "node:fs";
import test from "node:test";

import { requireNpmReleaseProvenance } from "../scripts/verify-npm-release-provenance.mjs";

const PUBLISH = "https://github.com/npm/attestation/tree/main/specs/publish/v0.1";
const PROVENANCE = "https://slsa.dev/provenance/v1";
const EXPECTED = {
  packageName: "@sigstore/bundle",
  version: "4.0.0",
  repository: "https://github.com/sigstore/sigstore-js",
  workflow: ".github/workflows/release.yml",
  ref: "refs/heads/main",
  commit: "21dd66d041593ad5d9fc2fe461131d8db868ad6f",
};
const DIGEST = Buffer.alloc(64, 7);
const INSTALLED = { version: EXPECTED.version, integrity: `sha512-${DIGEST.toString("base64")}` };
// This public certificate is from the npm registry's provenance for @sigstore/bundle@4.0.0.
const CERTIFICATE = new X509Certificate(readFileSync(new URL(
  "fixtures/npm-provenance-sigstore-bundle-4.0.0.pem",
  import.meta.url,
))).raw.toString("base64");

function fixture({
  repository = EXPECTED.repository,
  workflow = EXPECTED.workflow,
  ref = EXPECTED.ref,
  commit = EXPECTED.commit,
  name = "pkg:npm/%40sigstore/bundle@4.0.0",
  sha512 = DIGEST.toString("hex"),
  verificationMaterial = { certificate: { rawBytes: CERTIFICATE } },
} = {}) {
  const subject = [{ name, digest: { sha512 } }];
  const attestation = (predicateType, predicate) => ({
    predicateType,
    bundle: {
      dsseEnvelope: {
        payload: Buffer.from(JSON.stringify({ predicateType, subject, predicate })).toString("base64"),
      },
      verificationMaterial,
    },
  });
  const provenance = attestation(PROVENANCE, {
    buildDefinition: {
      buildType: "https://slsa-framework.github.io/github-actions-buildtypes/workflow/v1",
      externalParameters: { workflow: { repository, path: workflow, ref } },
      internalParameters: { github: { event_name: "push" } },
      resolvedDependencies: [{ uri: `git+${repository}@${ref}`, digest: { gitCommit: commit } }],
    },
  });
  return {
    invalid: [],
    missing: [],
    verified: [{
      name: EXPECTED.packageName,
      version: EXPECTED.version,
      registry: "https://registry.npmjs.org/",
      attestationBundles: [provenance, attestation(PUBLISH, {})],
    }],
  };
}

test("requires verified publish and provenance bundles for the installed tarball", () => {
  assert.equal(requireNpmReleaseProvenance(fixture(), INSTALLED, EXPECTED), INSTALLED.integrity);
  const chain = { x509CertificateChain: { certificates: [{ rawBytes: CERTIFICATE }] } };
  assert.equal(
    requireNpmReleaseProvenance(fixture({ verificationMaterial: chain }), INSTALLED, EXPECTED),
    INSTALLED.integrity,
  );
  assert.throws(
    () => requireNpmReleaseProvenance({ invalid: [], missing: [], verified: [] }, INSTALLED, EXPECTED),
    /no verified provenance/,
  );
  assert.throws(
    () => requireNpmReleaseProvenance({ ...fixture(), invalid: [{}] }, INSTALLED, EXPECTED),
    /invalid or missing signatures/,
  );
  const audit = fixture();
  const bundles = audit.verified[0].attestationBundles;
  const publish = bundles.pop();
  assert.throws(() => requireNpmReleaseProvenance(audit, INSTALLED, EXPECTED), /publish.*found 0/);
  bundles.push(publish, bundles[0]);
  assert.throws(() => requireNpmReleaseProvenance(audit, INSTALLED, EXPECTED), /provenance.*found 2/);
});

test("rejects a different package, tarball digest, workflow, ref, or source commit", () => {
  for (const override of [
    { name: "pkg:npm/%40sigstore/bundle@4.0.1" },
    { sha512: Buffer.alloc(64, 8).toString("hex") },
  ]) {
    assert.throws(
      () => requireNpmReleaseProvenance(fixture(override), INSTALLED, EXPECTED),
      /subject does not match/,
    );
  }
  for (const override of [
    { repository: "https://github.com/example/sigstore-js" },
    { workflow: ".github/workflows/other.yml" },
    { ref: "refs/tags/v4.0.0" },
  ]) {
    assert.throws(
      () => requireNpmReleaseProvenance(fixture(override), INSTALLED, EXPECTED),
      /signed GitHub repository, push event, workflow or ref/,
    );
  }
  assert.throws(
    () => requireNpmReleaseProvenance(fixture({ commit: "a".repeat(40) }), INSTALLED, EXPECTED),
    /signed GitHub source commit/,
  );
});

test("checks certificate identity independently of the provenance statement", () => {
  const ref = "refs/tags/v4.0.0";
  assert.throws(
    () => requireNpmReleaseProvenance(fixture({ ref }), INSTALLED, { ...EXPECTED, ref }),
    /certificate has a different signing workflow or ref/,
  );
  const commit = "b".repeat(40);
  assert.throws(
    () => requireNpmReleaseProvenance(fixture({ commit }), INSTALLED, { ...EXPECTED, commit }),
    /certificate has a different OIDC issuer, runner environment or source commit/,
  );
});
