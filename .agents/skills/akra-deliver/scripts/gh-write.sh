#!/usr/bin/env bash
# Runs scripts/gh-akra.sh as the repo-local GitHub login (`git config akra.githubLogin`) for one GitHub write
# (plan 46 §6.3). When AKRA_GITHUB_TOKEN is not set, it reads that login's token from the git credential helper.
# The token stays in this process environment and is never printed.
# Usage: bash .agents/skills/akra-deliver/scripts/gh-write.sh <gh-akra arguments>
set -euo pipefail

root="$(git rev-parse --show-toplevel)"
if [[ -z "${AKRA_GITHUB_TOKEN:-}" ]]; then
  login="$(git config --get akra.githubLogin || true)"
  if [[ -z "${login}" ]]; then
    echo "gh-write: git config akra.githubLogin is not set. Fix: see docs/reference/development.md#github-identity." >&2
    exit 1
  fi
  token="$(printf 'protocol=https\nhost=github.com\nusername=%s\n\n' "${login}" |
    GIT_TERMINAL_PROMPT=0 git credential fill 2>/dev/null | sed -n 's/^password=//p' || true)"
  if [[ -z "${token}" ]]; then
    echo "gh-write: the git credential helper has no github.com token for ${login}. Fix: sign in to github.com as ${login} with git, or set AKRA_GITHUB_TOKEN." >&2
    exit 1
  fi
  export AKRA_GITHUB_TOKEN="${token}"
fi
exec bash "${root}/scripts/gh-akra.sh" "$@"
