#!/usr/bin/env bash
# Verifies the GitHub build provenance of downloaded native release files (#3102).
# Usage: bash scripts/verify_native_attestation.sh --tag v1.2.3 --commit <40-hex> <file>...
# Checks: signed by this repository's release workflow, built from the given tag and commit,
# on a GitHub-hosted runner. Needs the GitHub CLI (gh attestation) and network access.
set -euo pipefail

repo="RefinedStone/akra-desktop"
workflow="${repo}/.github/workflows/release-native-assets.yml"
usage() {
  echo "usage: verify_native_attestation.sh --tag vX.Y.Z --commit <40-hex sha> <file>..."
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
while [[ $# -gt 0 ]]; do
  case "$1" in
    --tag) require_value "$1" "${2-}"; tag="$2"; shift 2 ;;
    --commit) require_value "$1" "${2-}"; commit="$2"; shift 2 ;;
    --repo) require_value "$1" "${2-}"; repo="$2"; workflow="${repo}/.github/workflows/release-native-assets.yml"; shift 2 ;;
    -*) echo "unknown option: $1" >&2; exit 2 ;;
    *) files+=("$1"); shift ;;
  esac
done
if [[ ! "${tag}" =~ ^v[0-9] ]] || [[ ! "${commit}" =~ ^[0-9a-f]{40}$ ]] || [[ ${#files[@]} -eq 0 ]]; then
  usage >&2
  exit 2
fi

for file in "${files[@]}"; do
  gh attestation verify "${file}" \
    --repo "${repo}" \
    --signer-workflow "${workflow}" \
    --source-ref "refs/tags/${tag}" \
    --source-digest "${commit}" \
    --deny-self-hosted-runners
done
echo "verified build provenance for ${#files[@]} file(s)"
