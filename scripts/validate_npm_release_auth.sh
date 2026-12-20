#!/usr/bin/env bash
set -euo pipefail

if (($# > 0)); then
  echo "validate_npm_release_auth: this command does not accept arguments" >&2
  exit 1
fi

if [[ "${GITHUB_ACTIONS:-}" != true || "${GITHUB_REPOSITORY:-}" != RefinedStone/akra-desktop ||
      "${GITHUB_EVENT_NAME:-}" != push || ! "${GITHUB_REF:-}" =~ ^refs/tags/v[0-9]+\.[0-9]+\.[0-9]+$ ||
      "${GITHUB_WORKFLOW_REF:-}" != "RefinedStone/akra-desktop/.github/workflows/release-native-assets.yml@${GITHUB_REF:-}" ||
      -z "${ACTIONS_ID_TOKEN_REQUEST_URL:-}" || -z "${ACTIONS_ID_TOKEN_REQUEST_TOKEN:-}" ||
      -n "${NODE_AUTH_TOKEN:-}${NPM_TOKEN:-}${NPM_ID_TOKEN:-}" ]]; then
  echo "validate_npm_release_auth: expected the official tag workflow with GitHub OIDC only" >&2
  exit 1
fi

if ! command -v npm >/dev/null 2>&1; then
  echo "validate_npm_release_auth: npm is required" >&2
  exit 1
fi

for command_name in chmod mkdir mktemp rm tr; do
  if ! command -v "${command_name}" >/dev/null 2>&1; then
    echo "validate_npm_release_auth: ${command_name} is required" >&2
    exit 1
  fi
done

umask 077
runtime_root="$(mktemp -d "${TMPDIR:-/tmp}/akra-npm-auth.XXXXXX")"
cleanup() {
  rm -rf -- "${runtime_root}"
}
trap cleanup EXIT

chmod 0700 "${runtime_root}"
mkdir -p "${runtime_root}/cache"
chmod 0700 "${runtime_root}/cache"

write_controlled_npm_config() {
  local destination="$1"
  cat > "${destination}" <<'EOF'
registry=https://registry.npmjs.org/
@refinedstone:registry=https://registry.npmjs.org/
EOF
  chmod 0600 "${destination}"
}

write_controlled_npm_config "${runtime_root}/.npmrc"
write_controlled_npm_config "${runtime_root}/user.npmrc"
: > "${runtime_root}/global.npmrc"
chmod 0600 "${runtime_root}/global.npmrc"
cat > "${runtime_root}/package.json" <<'EOF'
{"name":"akra-release-auth-runtime","private":true}
EOF
chmod 0600 "${runtime_root}/package.json"

while IFS= read -r variable_name; do
  normalized_variable_name="$(printf '%s' "${variable_name}" | LC_ALL=C tr '[:lower:]' '[:upper:]')"
  if [[ "${normalized_variable_name}" == NPM_CONFIG_* ]]; then
    unset "${variable_name}"
  fi
done < <(compgen -e)

export NPM_CONFIG_CACHE="${runtime_root}/cache"
export NPM_CONFIG_GLOBALCONFIG="${runtime_root}/global.npmrc"
export NPM_CONFIG_REGISTRY="https://registry.npmjs.org"
export NPM_CONFIG_UPDATE_NOTIFIER="false"
export NPM_CONFIG_USERCONFIG="${runtime_root}/user.npmrc"

probe="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/npm/scripts/check-trusted-publisher.mjs"
unset NODE_OPTIONS
if ! (
  cd "${runtime_root}"
  unset ACTIONS_ID_TOKEN_REQUEST_TOKEN ACTIONS_ID_TOKEN_REQUEST_URL
  [[ "$(npm --version)" == 11.21.3 ]]
); then
  echo "validate_npm_release_auth: expected npm 11.21.3 with OIDC dist-tag support" >&2
  exit 1
fi

(cd "${runtime_root}" && node "${probe}")
echo "npm trusted publisher exchange verified"
