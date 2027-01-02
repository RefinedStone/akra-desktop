#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${repo_root}"

for command_name in node npm python3; do
  if ! command -v "${command_name}" >/dev/null 2>&1; then
    echo "check_node_surfaces: ${command_name} is required" >&2
    exit 1
  fi
done

printf '\n==> repository Node script syntax\n'
for script_path in \
  scripts/capture_admin_graphic.mjs \
  scripts/capture_admin_validation_evidence.mjs \
  scripts/agent-plan.mjs \
  scripts/ci-plan-inputs.mjs \
  scripts/ci-impact-plan.mjs \
  scripts/ci-dev-plan.mjs \
  scripts/ci-dev-collect.mjs \
  scripts/ci-dev-run.mjs \
  scripts/ci-dev-control.mjs \
  scripts/ci-dev-evidence.mjs \
  scripts/ci-dev-github.mjs \
  scripts/configure-ci-branches.mjs \
  scripts/configure-release-tags.mjs \
  scripts/check_native_confirmation_process.mjs \
  scripts/ci-scope.mjs \
  scripts/ci-quality-bench.mjs \
  scripts/ci-quality-benchmark-admission.mjs \
  scripts/ci-quality-benchmark-runner.mjs \
  scripts/ci-quality-cargo-deny.mjs \
  scripts/npm-audit-gate.mjs \
  scripts/normalize_codex_app_server_schema.mjs \
  npm/scripts/publish-package.mjs \
  npm/scripts/stage-npm-packages.mjs \
  npm/scripts/verify-native-release-assets.mjs \
  npm/bin/akra.js; do
  node --check "${script_path}"
done

printf '\n==> shell script syntax\n'
node scripts/generate-kernel-skill.mjs --check
bash -n scripts/check_windows_portable.sh

printf '\n==> validation tool argument checks\n'
node --test \
  docs/plan/17-akra-desktop/scripts/client_count_validation.test.mjs \
  docs/validation/akra-v2-*.test.mjs \
  docs/validation/akra-v3-*.test.mjs

printf '\n==> CI, agent planning, and approval-package tests\n'
# Globs, so a new script test joins the gate without a second list.
node --test \
  .agents/skills/akra-deliver/scripts/pr-review-state.test.mjs \
  scripts/agent/*.test.mjs \
  scripts/*.test.mjs
python3 -I -B scripts/sonar-unpack-report.test.py

printf '\n==> tech blog worker tests\n'
blog_python=python3
if [[ -n "${CI:-}" ]]; then
  # The image tests skip without Pillow, and a runner has none. A venv keeps the system Python unchanged.
  blog_venv="$(mktemp -d)"
  python3 -m venv "${blog_venv}"
  blog_python="${blog_venv}/bin/python"
  "${blog_python}" -m pip install --quiet --disable-pip-version-check --no-deps --only-binary :all: \
    --require-hashes --requirement scripts/ci-python-requirements.txt
fi
"${blog_python}" -I -B tests/test_tech_blog.py
"${blog_python}" -I -B tests/test_tech_blog_studio.py

printf '\n==> admin browser behavior tests\n'
node --test assets/admin/scripts/*.test.mjs

printf '\n==> npm launcher tests\n'
npm --prefix npm test

printf '\n==> admin game dependencies\n'
npm --prefix assets/admin/game ci

printf '\n==> admin game dependency audit\n'
# High and critical advisories fail, except the dated exceptions in scripts/npm-audit-exceptions.json.
node scripts/npm-audit-gate.mjs assets/admin/game

printf '\n==> admin game typecheck\n'
npm --prefix assets/admin/game run check

printf '\n==> admin game reproducible build\n'
bundle_hash_before="$(git hash-object assets/admin/game/akra-diorama.js)"
npm --prefix assets/admin/game run build
bundle_hash_after="$(git hash-object assets/admin/game/akra-diorama.js)"
if [[ "${bundle_hash_before}" != "${bundle_hash_after}" ]]; then
  echo "check_node_surfaces: admin game bundle was stale before the check" >&2
  exit 1
fi

printf '\n==> desktop dependencies\n'
# Type checks, unit tests, and bundling do not need the Electron runtime binary.
ELECTRON_SKIP_BINARY_DOWNLOAD=1 npm --prefix desktop ci

printf '\n==> agent skill tests that need desktop dependencies\n'
node --test .agents/skills/akra-gateway-probe/scripts/gateway-probe.test.mjs

printf '\n==> desktop dependency audit\n'
# High and critical advisories fail, except the dated exceptions in scripts/npm-audit-exceptions.json.
node scripts/npm-audit-gate.mjs desktop

printf '\n==> desktop typecheck\n'
npm --prefix desktop run check

printf '\n==> desktop tests\n'
npm --prefix desktop test

printf '\n==> desktop build\n'
npm --prefix desktop run build

printf '\n==> desktop package SBOM tests\n'
npm --prefix desktop/packaging ci --ignore-scripts
npm --prefix desktop/packaging test

printf '\n==> admin offline asset policy\n'
if rg -n 'https?://|//(cdnjs|unpkg|esm\.sh|fastly\.jsdelivr)' \
  templates/admin \
  assets/admin/game/src \
  assets/admin/scripts; then
  echo "check_node_surfaces: admin source contains a remote runtime asset reference" >&2
  exit 1
fi
