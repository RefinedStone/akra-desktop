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
results=()
for check in "${checks[@]}"; do
  name="${check%%|*}"
  command="${check#*|}"
  log="${logs}/${name}.log"
  if ${command} >"${log}" 2>&1; then
    results+=("${name}" true "${log}")
  else
    ok=false
    results+=("${name}" false "${log}")
    printf '\n==> %s failed (%s). Last lines:\n' "${name}" "${command}" >&2
    tail -n 40 "${log}" >&2
  fi
done

# The log path comes from TMPDIR and may hold quotes or backslashes, so a JSON serializer writes the line.
node -e '
const args = process.argv.slice(1);
const checks = [];
for (let i = 0; i < args.length; i += 3) checks.push({ name: args[i], ok: args[i + 1] === "true", log: args[i + 2] });
console.log(JSON.stringify({ ok: checks.every((check) => check.ok), checks }));
' "${results[@]}"
[[ "${ok}" == true ]] || exit 2
