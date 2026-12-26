import type { StorageNode } from "./storageTypes";

type Reason = StorageNode["protection"][number];

/**
 * `check` 는 지우기 전에 사람이 볼 점이다. `unknown` 은 확인하지 못한 것이다. `fact` 는 경고가 아닌 관측이다.
 * 분석기가 내는 코드를 모두 적는다 (`test/storageReasons.test.ts`). 모르는 코드는 `check` 로 센다.
 */
type Kind = "check" | "unknown" | "fact";

export const REASONS: Record<string, { kind: Kind; title: string; description: string }> = {
  active_session: { kind: "check", title: "Akra 가 이 폴더에서 일하고 있습니다", description: "실행, 승인, 후속 처리 중 하나가 진행 중입니다." },
  repository_active_session: { kind: "check", title: "이 저장소의 대화가 실행 중입니다", description: "그 대화가 이 폴더를 쓰는지는 확인하지 못했습니다." },
  akra_runtime_slot: { kind: "check", title: "Akra 의 작업 슬롯입니다", description: "Akra 가 병렬 작업에 쓰는 폴더입니다. 이것만으로 비워도 되는지 판단할 수 없습니다." },
  akra_known_repository: { kind: "check", title: "Akra 가 쓰는 저장소입니다", description: "Akra 커널의 저장소와 이 폴더가 같습니다. 지금 쓰고 있는지는 따로 확인하십시오." },
  git_operation_locked: { kind: "check", title: "Git 작업의 잠금 파일이 있습니다", description: "Git 작업이 진행 중일 수 있습니다. 끝났다고 짐작하지 말고 확인하십시오." },
  index_conflicts: { kind: "check", title: "해결하지 않은 충돌이 있습니다", description: "Git 인덱스에 충돌 항목이 남아 있습니다. 작업 내용을 확인하십시오." },
  worktree_stat_changes: { kind: "check", title: "추적하는 파일이 인덱스와 다릅니다", description: "크기, 종류, 시각이 다르거나 없어진 파일이 있습니다. 내용이 바뀌었다고 확정한 것은 아닙니다. 작업 내용을 확인하십시오." },
  untracked_files: { kind: "check", title: "Git 에 넣지 않은 파일이 있습니다", description: "저장소의 무시 규칙을 적용해도 남는 파일입니다. 사용자 전역의 무시 규칙과 분석한 뒤의 변경은 보지 않았습니다." },
  untracked_observed: { kind: "check", title: "Git 인덱스에 없는 파일이 있습니다", description: "무시 규칙은 적용하지 않고 세었습니다. 그래서 Git 이 말하는 미추적 파일과 다를 수 있습니다." },
  index_changes: { kind: "check", title: "커밋하지 않은 변경이 인덱스에 있습니다", description: "인덱스가 HEAD 와 다릅니다. 작업 폴더의 내용은 보지 않았습니다." },
  local_commits: { kind: "check", title: "올리지 않은 커밋이 있습니다", description: "이 컴퓨터가 아는 원격 브랜치보다 앞선 커밋입니다. 원격을 새로 읽지는 않았습니다." },
  detached_head: { kind: "check", title: "브랜치에 있지 않습니다 (detached HEAD)", description: "여기서 만든 커밋은 어느 브랜치에도 없을 수 있습니다." },
  main_checkout: { kind: "check", title: "저장소의 기본 폴더입니다", description: "지우면 이 저장소의 다른 worktree 도 쓸 수 없게 될 수 있습니다." },
  bare_repository: { kind: "check", title: "작업 폴더가 없는 저장소입니다 (bare)", description: "커밋의 기록이 이 폴더에 있습니다." },
  linked_worktree: { kind: "check", title: "Git worktree 입니다", description: "폴더만 지우면 저장소에 등록이 남습니다. git worktree remove 로 지우십시오." },
  git_locked: { kind: "check", title: "잠근 worktree 입니다", description: "누군가 지우지 못하게 잠갔습니다." },
  submodule: { kind: "check", title: "다른 저장소의 서브모듈입니다", description: "위의 저장소가 이 폴더를 쓰고 있습니다." },

  runtime_unknown: { kind: "unknown", title: "Akra 가 쓰는 중인지 확인하지 못했습니다", description: "실행 중인 대화나 작업이 있을 수 있습니다." },
  runtime_candidates_partial: { kind: "unknown", title: "Akra 가 쓰는 저장소를 모두 확인하지 못했습니다", description: "조회 한도 때문에 일부만 보았습니다. 목록에 없어도 쓰는 중일 수 있습니다." },
  git_metadata_unverified: { kind: "unknown", title: "Git 의 상태를 확인하지 못했습니다", description: "Git 의 정보가 일부만 있거나, 밖에 있거나, 읽는 동안 바뀌었습니다. 그래서 Git 명령을 실행하지 않았습니다." },
  git_lock_unknown: { kind: "unknown", title: "Git 작업의 잠금을 모두 확인하지 못했습니다", description: "잠금이 없다고 판단할 수 없습니다." },
  registration_unknown: { kind: "unknown", title: "worktree 의 등록을 확인하지 못했습니다", description: "Git 에 물었지만 답을 받지 못했습니다." },
  registration_unmatched: { kind: "unknown", title: "맞는 worktree 등록을 찾지 못했습니다", description: "이 폴더가 어느 저장소의 것인지 확정하지 못했습니다." },
  index_unknown: { kind: "unknown", title: "커밋하지 않은 변경이 있는지 확인하지 못했습니다", description: "인덱스와 HEAD 를 비교하지 못했습니다." },
  index_paths_unknown: { kind: "unknown", title: "Git 인덱스를 확인하지 못했습니다", description: "읽기에 실패했거나, 한도를 넘었거나, 지원하지 않는 경로가 있습니다. 작업 트리의 상태를 알 수 없습니다." },
  worktree_stat_unknown: { kind: "unknown", title: "추적하는 파일의 일부를 비교하지 못했습니다", description: "링크, 접근 실패, 특수한 인덱스 항목, 조회 한도 때문입니다. 다른 점은 그대로 유효합니다." },
  ignore_unknown: { kind: "unknown", title: "저장소의 무시 규칙을 확인하지 못했습니다", description: "Git 에 넣지 않은 파일의 수에 무시한 파일도 들어 있을 수 있습니다." },
  upstream_unknown: { kind: "unknown", title: "올리지 않은 커밋이 있는지 확인하지 못했습니다", description: "원격 브랜치가 없거나 읽을 수 없습니다." },
  status_unknown: { kind: "unknown", title: "파일의 내용은 비교하지 않았습니다", description: "크기와 시각, 저장소의 규칙만 보았습니다. 이것만으로 내용이 같은지, 지워도 되는지 판단할 수 없습니다." },

  runtime_observed: { kind: "fact", title: "Akra 의 실행 상태를 보았습니다", description: "본 때에는 진행 중인 일이 없었습니다. 지워도 된다는 뜻은 아닙니다." },
  branch: { kind: "fact", title: "브랜치", description: "이 폴더가 연 브랜치입니다." },
  git_prunable: { kind: "fact", title: "Git 이 정리할 수 있다고 본 등록입니다", description: "등록에 대한 말입니다. 이 폴더의 용량을 비워도 된다는 뜻은 아닙니다." },
  index_unchanged: { kind: "fact", title: "인덱스가 HEAD 와 같습니다", description: "작업 폴더에 변경이 없다는 뜻은 아닙니다." },
  upstream_observed: { kind: "fact", title: "올리지 않은 커밋을 찾지 못했습니다", description: "이 컴퓨터가 아는 원격 브랜치와 비교했습니다. 원격을 새로 읽지는 않았습니다." },
  ignore_rules_observed: { kind: "fact", title: "저장소의 무시 규칙을 적용했습니다", description: "저장소의 .gitignore 와 info/exclude 를 적용했습니다. 전역의 무시 규칙은 보지 않았습니다." },
  worktree_stat_observed: { kind: "fact", title: "추적하는 파일을 인덱스와 비교했습니다", description: "크기, 종류, 시각만 비교했습니다. 이것이 같아도 내용이 같다는 뜻은 아닙니다." },
};

const ORDER: readonly Kind[] = ["check", "unknown", "fact"];
const LABELS: Record<Kind, string> = { check: "지우기 전에 확인할 점", unknown: "확인하지 못한 점", fact: "관측한 사실" };
const kindOf = ({ code }: Reason): Kind => REASONS[code]?.kind ?? "check";

/** 이유를 종류로 묶는다. 볼 점이 먼저이다. 빈 묶음은 없다. */
/** Gateway 는 실패를 코드로만 말한다. 사용자가 만날 수 있는 것의 뜻과 할 일이다. */
export const STORAGE_ERRORS: Record<string, string> = {
  storage_snapshot_unavailable: "분석 결과가 취소되었거나 만료되었습니다. 다시 분석하세요.",
  storage_snapshot_interrupted: "분석이 끝나기 전에 멈췄습니다. 다시 분석하세요.",
  storage_snapshot_pending: "분석 결과를 아직 쓰고 있습니다. 잠시 뒤에 다시 하세요.",
  storage_not_found: "이 항목은 지금의 분석 결과에 없습니다.",
  storage_path_changed: "분석한 뒤에 폴더가 바뀌었습니다. 다시 분석하세요.",
  storage_volume_changed: "분석하는 동안 디스크가 바뀌었습니다. 다시 분석하세요.",
  storage_volume_unverified: "이 위치가 어느 디스크에 있는지 확인하지 못했습니다.",
  storage_volume_not_found: "디스크를 찾지 못했습니다. 연결되어 있는지 확인하세요.",
  storage_unsupported_os: "이 운영체제에서는 저장 공간을 분석할 수 없습니다.",
  storage_live_unavailable: "진행 중인 분석을 읽지 못했습니다.",
  storage_priority_unavailable: "먼저 볼 폴더로 넣지 못했습니다. 분석이 끝났을 수 있습니다.",
  storage_priority_queue_full: "먼저 볼 폴더가 많이 밀려 있습니다. 잠시 뒤에 다시 하세요.",
  storage_share_unavailable: "공유가 해제되었거나 만료되었습니다.",
  storage_share_limit: "공유가 너무 많습니다. 쓰지 않는 공유를 해제하세요.",
};

/** 화면에 보일 글이다. 오류의 이름은 빼고, 코드에 글이 붙어 있으면 그 글을, 아는 코드이면 뜻을 보인다. 괄호 안의 코드는 문제를 찾을 때 쓴다. */
export function storageErrorText(error: unknown): string {
  const text = error instanceof Error ? error.message : String(error);
  const [, code, detail] = /^([a-z]+(?:_[a-z]+)+)(?:: ([^]+))?$/.exec(text) ?? [];
  if (detail) return detail;
  return code && STORAGE_ERRORS[code] ? `${STORAGE_ERRORS[code]} (${code})` : text;
}

export function reasonGroups(reasons: readonly Reason[]): { kind: Kind; label: string; reasons: Reason[] }[] {
  return ORDER.map((kind) => ({ kind, label: LABELS[kind], reasons: reasons.filter((reason) => kindOf(reason) === kind) }))
    .filter((group) => group.reasons.length > 0);
}
