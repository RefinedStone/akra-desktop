#!/usr/bin/env bash
# Verifies GitHub attestations on downloaded native release files (#3102).
# Usage: bash scripts/verify_native_attestation.sh [--sbom] --tag v1.2.3 --commit <40-hex> <file>...
# Checks: signed by this repository's release workflow, built from the given tag and commit,
# on a GitHub-hosted runner. Requires GitHub CLI 2.102.0 or later and network access.
set -euo pipefail

repo="RefinedStone/akra-desktop"
workflow="${repo}/.github/workflows/release-native-assets.yml"
usage() {
  echo "usage: verify_native_attestation.sh [--sbom] --tag vX.Y.Z --commit <40-hex sha> <file>..."
}

require_value() {
  if [[ -z "${2-}" ]]; then
    echo "verify_native_attestation: missing value for $1" >&2
    usage >&2
    exit 1
  fi
}

tag=""
commit=""
files=()
predicate_flags=()
description="build provenance"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --tag) require_value "$1" "${2-}"; tag="$2"; shift 2 ;;
    --commit) require_value "$1" "${2-}"; commit="$2"; shift 2 ;;
    --repo) require_value "$1" "${2-}"; repo="$2"; workflow="${repo}/.github/workflows/release-native-assets.yml"; shift 2 ;;
    --sbom) predicate_flags=(--predicate-type https://cyclonedx.org/bom); description="CycloneDX SBOM"; shift ;;
    -*) echo "unknown option: $1" >&2; exit 2 ;;
    *) files+=("$1"); shift ;;
  esac
done
if [[ ! "${tag}" =~ ^v[0-9] ]] || [[ ! "${commit}" =~ ^[0-9a-f]{40}$ ]] || [[ ${#files[@]} -eq 0 ]]; then
  usage >&2
  exit 2
fi

# Older versions do not enforce exact workflow and source-ref matching.
version_pattern='^gh version ([0-9]+)\.([0-9]+)\.[0-9]+([[:space:]]|$)'
if ! version_output=$(gh --version 2>/dev/null) || ! [[ "${version_output}" =~ ${version_pattern} ]] ||
  (( 10#${BASH_REMATCH[1]} < 2 || (10#${BASH_REMATCH[1]} == 2 && 10#${BASH_REMATCH[2]} < 102) )); then
  echo "verify_native_attestation: GitHub CLI 2.102.0 or later is required" >&2
  exit 1
fi

# Bash 3.2 of macOS treats an empty array as unset under `set -u`.
for file in "${files[@]}"; do
  gh attestation verify "${file}" \
    --repo "${repo}" \
    --signer-workflow "${workflow}" \
    --source-ref "refs/tags/${tag}" \
    --source-digest "${commit}" \
    --deny-self-hosted-runners ${predicate_flags[@]+"${predicate_flags[@]}"}
done
echo "verified ${description} for ${#files[@]} file(s)"
