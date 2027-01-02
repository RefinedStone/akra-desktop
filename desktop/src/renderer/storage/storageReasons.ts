import { t } from "../../shared/i18n";
import type { StorageNode } from "./storageTypes";

type Reason = StorageNode["protection"][number];

/**
 * `check` 는 지우기 전에 사람이 볼 점이다. `unknown` 은 확인하지 못한 것이다. `fact` 는 경고가 아닌 관측이다.
 * 분석기가 내는 코드를 모두 적는다 (`test/storageReasons.test.ts`). 모르는 코드는 `check` 로 센다.
 */
type Kind = "check" | "unknown" | "fact";

export const REASONS: Record<string, { kind: Kind; title: string; description: string }> = {
  active_session: { kind: "check", title: t("storage.akraWorks"), description: t("storage.akraWorksNote") },
  repository_active_session: { kind: "check", title: t("storage.threadRuns"), description: t("storage.threadRunsNote") },
  akra_runtime_slot: { kind: "check", title: t("storage.akraSlot"), description: t("storage.akraSlotNote") },
  akra_known_repository: { kind: "check", title: t("storage.akraRepository"), description: t("storage.akraRepositoryNote") },
  git_operation_locked: { kind: "check", title: t("storage.gitLock"), description: t("storage.gitLockNote") },
  index_conflicts: { kind: "check", title: t("storage.gitConflict"), description: t("storage.gitConflictNote") },
  worktree_stat_changes: { kind: "check", title: t("storage.trackedDiffer"), description: t("storage.trackedDifferNote") },
  untracked_files: { kind: "check", title: t("storage.untracked"), description: t("storage.untrackedNote") },
  untracked_observed: { kind: "check", title: t("storage.notInIndex"), description: t("storage.notInIndexNote") },
  index_changes: { kind: "check", title: t("storage.staged"), description: t("storage.stagedNote") },
  local_commits: { kind: "check", title: t("storage.unpushed"), description: t("storage.unpushedNote") },
  detached_head: { kind: "check", title: t("storage.detached"), description: t("storage.detachedNote") },
  main_checkout: { kind: "check", title: t("storage.mainFolder"), description: t("storage.mainFolderNote") },
  bare_repository: { kind: "check", title: t("storage.bare"), description: t("storage.bareNote") },
  linked_worktree: { kind: "check", title: t("storage.worktree"), description: t("storage.worktreeNote") },
  git_locked: { kind: "check", title: t("storage.lockedWorktree"), description: t("storage.lockedWorktreeNote") },
  submodule: { kind: "check", title: t("storage.submodule"), description: t("storage.submoduleNote") },

  runtime_unknown: { kind: "unknown", title: t("storage.akraUnknown"), description: t("storage.akraUnknownNote") },
  runtime_candidates_partial: { kind: "unknown", title: t("storage.akraPartly"), description: t("storage.akraPartlyNote") },
  git_metadata_unverified: { kind: "unknown", title: t("storage.gitUnknown"), description: t("storage.gitUnknownNote") },
  git_lock_unknown: { kind: "unknown", title: t("storage.locksUnknown"), description: t("storage.locksUnknownNote") },
  registration_unknown: { kind: "unknown", title: t("storage.registrationUnknown"), description: t("storage.registrationUnknownNote") },
  registration_unmatched: { kind: "unknown", title: t("storage.registrationMissing"), description: t("storage.registrationMissingNote") },
  index_unknown: { kind: "unknown", title: t("storage.stagedUnknown"), description: t("storage.stagedUnknownNote") },
  index_paths_unknown: { kind: "unknown", title: t("storage.indexUnknown"), description: t("storage.indexUnknownNote") },
  worktree_stat_unknown: { kind: "unknown", title: t("storage.trackedPartly"), description: t("storage.trackedPartlyNote") },
  ignore_unknown: { kind: "unknown", title: t("storage.ignoreUnknown"), description: t("storage.ignoreUnknownNote") },
  upstream_unknown: { kind: "unknown", title: t("storage.unpushedUnknown"), description: t("storage.unpushedUnknownNote") },
  status_unknown: { kind: "unknown", title: t("storage.contentsUnknown"), description: t("storage.contentsUnknownNote") },

  runtime_observed: { kind: "fact", title: t("storage.akraSeen"), description: t("storage.akraSeenNote") },
  branch: { kind: "fact", title: t("storage.branch"), description: t("storage.branchNote") },
  git_prunable: { kind: "fact", title: t("storage.prunable"), description: t("storage.prunableNote") },
  index_unchanged: { kind: "fact", title: t("storage.indexSame"), description: t("storage.indexSameNote") },
  upstream_observed: { kind: "fact", title: t("storage.pushed"), description: t("storage.pushedNote") },
  ignore_rules_observed: { kind: "fact", title: t("storage.ignoreApplied"), description: t("storage.ignoreAppliedNote") },
  worktree_stat_observed: { kind: "fact", title: t("storage.trackedSame"), description: t("storage.trackedSameNote") },
};

const ORDER: readonly Kind[] = ["check", "unknown", "fact"];
const LABELS: Record<Kind, string> = { check: t("storage.groupCheck"), unknown: t("storage.groupUnknown"), fact: t("storage.groupFact") };
const kindOf = ({ code }: Reason): Kind => REASONS[code]?.kind ?? "check";

/** 이유를 종류로 묶는다. 볼 점이 먼저이다. 빈 묶음은 없다. */
/** Gateway 는 실패를 코드로만 말한다. 사용자가 만날 수 있는 것의 뜻과 할 일이다. */
export const STORAGE_ERRORS: Record<string, string> = {
  storage_snapshot_unavailable: t("storage.errorUnavailable"),
  storage_snapshot_interrupted: t("storage.errorInterrupted"),
  storage_snapshot_pending: t("storage.errorPending"),
  storage_not_found: t("storage.errorNotFound"),
  storage_path_changed: t("storage.errorPathChanged"),
  storage_volume_changed: t("storage.errorVolumeChanged"),
  storage_volume_unverified: t("storage.errorVolumeUnknown"),
  storage_volume_not_found: t("storage.errorVolumeMissing"),
  storage_low_space: t("storage.errorLowSpace"),
  storage_unsupported_os: t("storage.errorSystem"),
  storage_cleanup_unavailable: t("storage.errorCleanup"),
  storage_live_unavailable: t("storage.errorLive"),
  storage_priority_unavailable: t("storage.errorPriority"),
  storage_priority_queue_full: t("storage.errorQueue"),
  storage_share_unavailable: t("storage.errorShare"),
  storage_share_limit: t("storage.errorShareLimit"),
};

/** 화면에 보일 글이다. 코드에 글이 붙어 있으면 그 글을, 아는 코드이면 뜻을 보인다. 괄호 안의 코드는 문제를 찾을 때 쓴다. */
export function storageErrorText(error: unknown): string {
  const text = error instanceof Error ? error.message : String(error);
  const [, code, detail] = /^([a-z]+(?:_[a-z]+)+)(?:: ([^]+))?$/.exec(text) ?? [];
  const sentence = detail ?? STORAGE_ERRORS[code ?? ""];
  return sentence ? `${sentence} (${code})` : text;
}

export function reasonGroups(reasons: readonly Reason[]): { kind: Kind; label: string; reasons: Reason[] }[] {
  return ORDER.map((kind) => ({ kind, label: LABELS[kind], reasons: reasons.filter((reason) => kindOf(reason) === kind) }))
    .filter((group) => group.reasons.length > 0);
}
