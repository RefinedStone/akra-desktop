#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage:
  bash scripts/cleanup_merged_worktrees.sh [options]

Without --branch or --path, every merged worktree is a target, except one whose
branch has no commit of its own or that holds ignored files other than build output.

Options:
  --apply               Perform the cleanup. Default is dry-run.
  --base <ref>          Base ref that finished branches must be merged into.
                        Default: origin/dev
  --remote <name>       Remote to delete merged branch refs from. Default: origin
  --branch <name>       Clean up this finished branch explicitly. May be repeated.
  --path <path>         Clean up this finished worktree path explicitly. May be repeated.
  --allow-unmerged-explicit
                        Allow explicit targets to be removed even when the
                        branch is not merged into --base. Use only for abandoned
                        lanes whose local and remote branch refs are disposable.
                        The remote branch is still deleted only when its tip
                        equals the local tip or is merged into --base.
  --force-dirty         Allow explicit targets to be removed even when the
                        worktree is dirty. Use only after the lane is finished
                        and any remaining local changes are disposable.
  --keep-branch <name>  Skip this branch. May be repeated.
  --keep-path <path>    Skip this worktree path. May be repeated.
  --allow-empty-explicit-targets
                        Allow explicit --branch/--path requests to match no
                        worktree entries without failing.
  -h, --help            Show this help text.
EOF
}

require_value() {
  local option="$1"
  local value="${2-}"
  if [[ -z "${value}" ]]; then
    printf 'missing value for %s\n' "${option}" >&2
    exit 1
  fi
}

canonicalize_path() {
  python3 -c 'import os, sys; print(os.path.realpath(sys.argv[1]))' "$1"
}

path_is_kept() {
  local candidate="$1"
  local kept
  for kept in "${keep_paths[@]}"; do
    if [[ "${candidate}" == "${kept}" ]]; then
      return 0
    fi
  done
  return 1
}

branch_is_kept() {
  local candidate="$1"
  local kept
  for kept in "${keep_branches[@]}"; do
    if [[ "${candidate}" == "${kept}" ]]; then
      return 0
    fi
  done
  return 1
}

path_is_targeted() {
  local candidate="$1"
  local target
  for target in "${target_paths[@]+"${target_paths[@]}"}"; do
    if [[ "${candidate}" == "${target}" ]]; then
      return 0
    fi
  done
  return 1
}

branch_is_targeted() {
  local candidate="$1"
  local target
  for target in "${target_branches[@]+"${target_branches[@]}"}"; do
    if [[ "${candidate}" == "${target}" ]]; then
      return 0
    fi
  done
  return 1
}

mark_target_match() {
  local value="$1"
  shift
  local seen
  for seen in "$@"; do
    if [[ "${seen}" == "${value}" ]]; then
      return 0
    fi
  done
  return 1
}


branch_is_parallel_agent_slot() {
  local candidate="$1"
  [[ "${candidate}" == akra-agent/slot-* ]]
}

worktree_is_clean() {
  local path="$1"
  if [[ ! -d "${path}" ]]; then
    return 1
  fi
  [[ -z "$(git -C "${path}" status --porcelain --untracked-files=normal)" ]]
}

branch_is_merged_into_base() {
  local branch_name="$1"
  git merge-base --is-ancestor "${branch_name}" "${base_ref}"
}

# A new branch is an ancestor of the base too. Only its reflog shows that work was committed on it.
branch_has_own_commit() {
  local branch_name="$1"
  [[ -n "$(git log -g -1 -E --grep-reflog='^(commit|cherry-pick|revert|am)' --format=%H "refs/heads/${branch_name}" --)" ]]
}

# Prints the ignored files that a build cannot make again, for example `.env` or notes in `artifacts/`.
ignored_files_to_keep() {
  local path="$1"
  # `status.showUntrackedFiles=no` of the user would hide them.
  git -C "${path}" status --porcelain --ignored --untracked-files=normal \
    | sed -nE 's/^!! //p' \
    | sed -E '/(^|\/)(target|node_modules|dist|out|scenario-out|coverage|test-results|playwright-report|blob-report|__pycache__|\.vite|\.scannerwork)\/$/d'
}

branch_changes_are_in_base() {
  local branch_name="$1"
  local cherry_output
  local line

  if ! cherry_output="$(git cherry "${base_ref}" "${branch_name}")"; then
    return 1
  fi
  while IFS= read -r line; do
    if [[ "${line}" == +* ]]; then
      return 1
    fi
  done <<< "${cherry_output}"
  return 0
}

remote_branch_exists() {
  local branch_name="$1"
  git show-ref --verify --quiet "refs/remotes/${remote_name}/${branch_name}"
}

delete_remote_branch_if_integrated() {
  local branch_name="$1"
  local local_sha="$2"
  local remote_sha

  if ! remote_sha="$(git ls-remote "${remote_name}" "refs/heads/${branch_name}")"; then
    printf 'keeping remote branch %s/%s: could not read the remote tip\n' "${remote_name}" "${branch_name}"
    return 0
  fi
  remote_sha="${remote_sha%%[[:space:]]*}"
  if [[ -z "${remote_sha}" ]]; then
    printf 'remote branch %s/%s is already gone\n' "${remote_name}" "${branch_name}"
    return 0
  fi
  # The local tip passed the merge checks; any other remote tip must itself be merged into the base.
  if [[ "${remote_sha}" != "${local_sha}" ]] \
    && ! git merge-base --is-ancestor "${remote_sha}" "${base_ref}" 2>/dev/null; then
    printf 'keeping remote branch %s/%s: remote tip %s differs from the local tip %s and is not merged into %s\n' \
      "${remote_name}" "${branch_name}" "${remote_sha}" "${local_sha}" "${base_ref}"
    return 0
  fi
  # The lease makes the remote refuse the delete when the tip moved after the check above.
  if ! git push --force-with-lease="refs/heads/${branch_name}:${remote_sha}" \
    "${remote_name}" --delete "${branch_name}"; then
    printf 'keeping remote branch %s/%s: the remote refused to delete tip %s\n' \
      "${remote_name}" "${branch_name}" "${remote_sha}"
  fi
}

apply_cleanup() {
  local path="$1"
  local branch_name="$2"
  local explicit_target="$3"
  local force_remove_path="$4"
  local local_sha

  local_sha="$(git rev-parse --verify --quiet "refs/heads/${branch_name}")"
  printf 'removing worktree %s (%s)\n' "${path}" "${branch_name}"
  if [[ "${force_remove_path}" == "true" || ("${explicit_target}" == "true" && "${force_dirty}" == "true") ]]; then
    if [[ -d "${path}" ]]; then
      git worktree remove --force "${path}"
    else
      # The directory is gone but its registration still holds the branch; drop the stale entry first.
      git worktree prune
    fi
    git branch -D "${branch_name}"
  else
    if [[ -d "${path}" ]]; then
      git worktree remove "${path}"
    fi
    # `git branch -d` compares with the local HEAD or the upstream, not with the base, so check the base here.
    if [[ "${explicit_target}" == "true" ]] || branch_is_merged_into_base "${branch_name}"; then
      git branch -D "${branch_name}"
    else
      git branch -d "${branch_name}"
    fi
  fi
  if remote_branch_exists "${branch_name}"; then
    delete_remote_branch_if_integrated "${branch_name}" "${local_sha}"
  fi
}

report_cleanup() {
  local mode_label="$1"
  local reason="$2"
  local path="$3"
  local branch_name="$4"
  printf '[%s] %s :: %s (%s)\n' "${mode_label}" "${reason}" "${path}" "${branch_name}"
}

apply_mode=false
allow_unmerged_explicit=false
force_dirty=false
allow_empty_explicit_targets=false
base_ref="origin/dev"
remote_name="origin"
target_branches=()
target_paths=()
keep_branches=("dev" "main" "prerelease")
keep_paths=()
matched_target_branches=()
matched_target_paths=()
pending_paths=()
pending_branches=()
pending_explicit_flags=()
pending_missing_path_flags=()



while (($# > 0)); do
  case "$1" in
    --apply)
      apply_mode=true
      shift
      ;;
    --allow-unmerged-explicit)
      allow_unmerged_explicit=true
      shift
      ;;
    --allow-empty-explicit-targets)
      allow_empty_explicit_targets=true
      shift
      ;;
    --force-dirty)
      force_dirty=true
      shift
      ;;
    --base)
      require_value "$1" "${2-}"
      base_ref="$2"
      shift 2
      ;;
    --remote)
      require_value "$1" "${2-}"
      remote_name="$2"
      shift 2
      ;;
    --branch)
      require_value "$1" "${2-}"
      target_branches+=("$2")
      shift 2
      ;;
    --path)
      require_value "$1" "${2-}"
      target_paths+=("$(canonicalize_path "$2")")
      shift 2
      ;;
    --keep-branch)
      require_value "$1" "${2-}"
      keep_branches+=("$2")
      shift 2
      ;;
    --keep-path)
      require_value "$1" "${2-}"
      keep_paths+=("$(canonicalize_path "$2")")
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'unknown option: %s\n' "$1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

repo_root="$(git rev-parse --show-toplevel 2>/dev/null || true)"
if [[ -z "${repo_root}" ]]; then
  printf 'cleanup_merged_worktrees: not inside a git repository\n' >&2
  exit 1
fi
repo_root="$(canonicalize_path "${repo_root}")"
current_dir="$(canonicalize_path "${PWD}")"

if ! git rev-parse --verify --quiet "${base_ref}" >/dev/null; then
  printf 'cleanup_merged_worktrees: base ref not found: %s\n' "${base_ref}" >&2
  exit 1
fi

keep_paths+=("${repo_root}" "${current_dir}")
base_branch_name="${base_ref#${remote_name}/}"
keep_branches+=("${base_branch_name}")

removed_count=0
dry_run_count=0
skipped_count=0
targeted_mode=false
missing_explicit_targets=()


if ((${#target_branches[@]} > 0 || ${#target_paths[@]} > 0)); then
  targeted_mode=true
fi

current_path=""
current_branch=""
current_locked=false

process_entry() {
  local path="$1"
  local branch_ref="$2"
  local path_locked="$3"
  local branch_name
  local branch_integrated=false
  local explicitly_targeted=false
  local path_missing=false
  local ignored_files

  if [[ -z "${path}" || -z "${branch_ref}" ]]; then
    return 0
  fi

  branch_name="${branch_ref#refs/heads/}"
  path="$(canonicalize_path "${path}")"

  if branch_is_targeted "${branch_name}"; then
    explicitly_targeted=true
    if ! mark_target_match "${branch_name}" "${matched_target_branches[@]+${matched_target_branches[@]}}"; then
      matched_target_branches+=("${branch_name}")
    fi
  fi
  if path_is_targeted "${path}"; then
    explicitly_targeted=true
    if ! mark_target_match "${path}" "${matched_target_paths[@]+${matched_target_paths[@]}}"; then
      matched_target_paths+=("${path}")
    fi
  fi

  if [[ ! -d "${path}" ]]; then
    path_missing=true
  fi

  if [[ "${targeted_mode}" == "true" && "${explicitly_targeted}" != "true" ]]; then
    report_cleanup "skip" "not in explicit target set" "${path}" "${branch_name}"
    skipped_count=$((skipped_count + 1))
    return 0
  fi

  if path_is_kept "${path}"; then
    report_cleanup "skip" "kept path" "${path}" "${branch_name}"
    skipped_count=$((skipped_count + 1))
    return 0
  fi

  if branch_is_kept "${branch_name}"; then
    report_cleanup "skip" "kept branch" "${path}" "${branch_name}"
    skipped_count=$((skipped_count + 1))
    return 0
  fi

  if branch_is_parallel_agent_slot "${branch_name}"; then
    report_cleanup "skip" "parallel agent slot is managed by runtime cleanup" "${path}" "${branch_name}"
    skipped_count=$((skipped_count + 1))
    return 0
  fi

  if branch_is_merged_into_base "${branch_name}"; then
    branch_integrated=true
  elif [[ "${explicitly_targeted}" == "true" ]] && branch_changes_are_in_base "${branch_name}"; then
    branch_integrated=true
  fi

  if [[ "${branch_integrated}" != "true" ]]; then
    if [[ "${explicitly_targeted}" == "true" && "${allow_unmerged_explicit}" == "true" ]]; then
      report_cleanup "warn" "explicit target is not merged into ${base_ref}; allowed by --allow-unmerged-explicit" "${path}" "${branch_name}"
    else
      report_cleanup "skip" "branch not merged into ${base_ref}" "${path}" "${branch_name}"
      skipped_count=$((skipped_count + 1))
      return 0
    fi
  fi

  if [[ "${path_locked}" == "true" ]]; then
    # Git does not remove or prune a locked worktree, so its branch cannot be deleted.
    report_cleanup "skip" "locked worktree; unlock it to clean up" "${path}" "${branch_name}"
    skipped_count=$((skipped_count + 1))
    return 0
  fi

  if [[ "${path_missing}" == "true" ]]; then
    if [[ "${apply_mode}" == "true" ]]; then
      pending_paths+=("${path}")
      pending_branches+=("${branch_name}")
      pending_explicit_flags+=("${explicitly_targeted}")
      pending_missing_path_flags+=("true")
    else
      report_cleanup "dry-run" "missing worktree path eligible for cleanup" "${path}" "${branch_name}"
      dry_run_count=$((dry_run_count + 1))
    fi
    return 0
  fi

  if ! worktree_is_clean "${path}"; then
    if [[ "${explicitly_targeted}" == "true" && "${force_dirty}" == "true" ]]; then
      if [[ "${apply_mode}" == "true" ]]; then
        pending_paths+=("${path}")
        pending_branches+=("${branch_name}")
        pending_explicit_flags+=("${explicitly_targeted}")
        pending_missing_path_flags+=("false")
      else
        report_cleanup "dry-run" "explicit dirty target eligible with --force-dirty" "${path}" "${branch_name}"
        dry_run_count=$((dry_run_count + 1))
      fi
      return 0
    fi
    report_cleanup "skip" "dirty worktree" "${path}" "${branch_name}"
    skipped_count=$((skipped_count + 1))
    return 0
  fi

  if [[ "${explicitly_targeted}" != "true" ]]; then
    if ! branch_has_own_commit "${branch_name}"; then
      report_cleanup "skip" "no commit was made on this branch; use --branch to remove it" "${path}" "${branch_name}"
      skipped_count=$((skipped_count + 1))
      return 0
    fi
    ignored_files="$(ignored_files_to_keep "${path}")"
    if [[ -n "${ignored_files}" ]]; then
      report_cleanup "skip" "ignored files would be lost (${ignored_files//$'\n'/, }); use --branch to remove it" "${path}" "${branch_name}"
      skipped_count=$((skipped_count + 1))
      return 0
    fi
  fi

  if [[ "${apply_mode}" == "true" ]]; then
    pending_paths+=("${path}")
    pending_branches+=("${branch_name}")
    pending_explicit_flags+=("${explicitly_targeted}")
    pending_missing_path_flags+=("false")
  else
    report_cleanup "dry-run" "eligible for cleanup" "${path}" "${branch_name}"
    dry_run_count=$((dry_run_count + 1))
  fi
}


while IFS= read -r line || [[ -n "${line}" ]]; do
  if [[ -z "${line}" ]]; then
    process_entry "${current_path}" "${current_branch}" "${current_locked}"
    current_path=""
    current_branch=""
    current_locked=false
    continue
  fi

  case "${line}" in
    worktree\ *)
      current_path="${line#worktree }"
      ;;
    branch\ refs/heads/*)
      current_branch="${line#branch }"
      ;;
    locked|locked\ *)
      current_locked=true
      ;;
  esac
done < <(git worktree list --porcelain)

process_entry "${current_path}" "${current_branch}" "${current_locked}"

if [[ "${targeted_mode}" == "true" ]]; then
  for branch_name in "${target_branches[@]+${target_branches[@]}}"; do
    if ! mark_target_match "${branch_name}" "${matched_target_branches[@]+${matched_target_branches[@]}}"; then
      missing_explicit_targets+=("branch:${branch_name}")
    fi
  done
  for current_path in "${target_paths[@]+${target_paths[@]}}"; do
    if ! mark_target_match "${current_path}" "${matched_target_paths[@]+${matched_target_paths[@]}}"; then
      missing_explicit_targets+=("path:${current_path}")
    fi
  done

  if ((${#missing_explicit_targets[@]} > 0)); then
    if [[ "${allow_empty_explicit_targets}" == "true" ]]; then
      printf 'cleanup_merged_worktrees: explicit targets not found: %s; allowed by --allow-empty-explicit-targets\n' "$(IFS=', '; printf '%s' "${missing_explicit_targets[*]}")" >&2
    else
      printf 'cleanup_merged_worktrees: explicit targets not found: %s; rerun with --allow-empty-explicit-targets to allow this\n' "$(IFS=', '; printf '%s' "${missing_explicit_targets[*]}")" >&2
      exit 1
    fi
  fi
fi
if [[ "${apply_mode}" == "true" ]]; then
  for idx in "${!pending_paths[@]}"; do
    apply_cleanup \
      "${pending_paths[$idx]}" \
      "${pending_branches[$idx]}" \
      "${pending_explicit_flags[$idx]}" \
      "${pending_missing_path_flags[$idx]}"
    removed_count=$((removed_count + 1))
  done
fi
if [[ "${apply_mode}" == "true" ]]; then
  git worktree prune
  printf 'cleanup complete: removed %d worktree(s), skipped %d\n' "${removed_count}" "${skipped_count}"
else
  printf 'dry-run complete: %d eligible, %d skipped\n' "${dry_run_count}" "${skipped_count}"
fi
