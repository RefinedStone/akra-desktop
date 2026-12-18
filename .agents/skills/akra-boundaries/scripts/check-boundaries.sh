#!/usr/bin/env bash
# Runs the Akra architecture boundary checks in order and prints one JSON line (plan 46 §6.3):
# {"ok":bool,"checks":[{"name":...,"ok":bool,"log":path}]}. A failed check prints its log tail on stderr.
# The checks and their judgement live in the tests; this script only chooses which ones run.
# Usage: bash .agents/skills/akra-boundaries/scripts/check-boundaries.sh
# Exit 0 all pass, 2 a check failed.
set -uo pipefail

root="$(git rev-parse --show-toplevel)"
cd "${root}"
tmp="${TMPDIR:-/tmp}"
logs="$(mktemp -d "${tmp%/}/akra-boundaries.XXXXXX")"
checks=(
  "architecture_boundaries|cargo test --locked --test architecture_boundaries"
  "kernel_headless_boundaries|cargo test --locked --test kernel_headless_boundaries"
  "crate_boundaries|node scripts/check_crate_boundaries.mjs"
)

ok=true
entries=()
for check in "${checks[@]}"; do
  name="${check%%|*}"
  command="${check#*|}"
  log="${logs}/${name}.log"
  if ${command} >"${log}" 2>&1; then
    entries+=("{\"name\":\"${name}\",\"ok\":true,\"log\":\"${log}\"}")
  else
    ok=false
    entries+=("{\"name\":\"${name}\",\"ok\":false,\"log\":\"${log}\"}")
    printf '\n==> %s failed (%s). Last lines:\n' "${name}" "${command}" >&2
    tail -n 40 "${log}" >&2
  fi
done

printf '{"ok":%s,"checks":[%s]}\n' "${ok}" "$(IFS=,; echo "${entries[*]}")"
[[ "${ok}" == true ]] || exit 2
