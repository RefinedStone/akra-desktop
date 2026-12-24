// 고른 폴더를 지우기 전에 볼 점이다. Akra 는 파일을 지우지 않는다. 사람이 탐색기에서 지우기 전에 읽으라고 상세의 위쪽에 둔다.
// 한 줄로 접고, 펼치면 하나씩 뜻과 관측한 근거를 보인다.
import type { StorageNode } from "./storageTypes";

type Reason = StorageNode["protection"][number];

/** `unknown` 은 위험을 찾은 것이 아니라 확인하지 못한 것이다. 따로 센다. */
const REASONS: Record<string, { title: string; description: string; unknown?: true }> = {
  akra_known_repository: {
    title: "Akra 가 쓰는 저장소입니다",
    description: "Akra 커널의 저장소와 이 폴더가 같습니다. 지금 쓰고 있는지는 따로 확인하십시오.",
  },
  runtime_candidates_partial: {
    title: "Akra 가 쓰는 저장소를 모두 확인하지 못했습니다",
    description: "조회 한도 때문에 일부만 보았습니다. 목록에 없어도 쓰는 중일 수 있습니다.",
    unknown: true,
  },
  untracked_observed: {
    title: "Git 인덱스에 없는 파일이 있습니다",
    description: "무시 규칙은 적용하지 않고 세었습니다. 그래서 Git 이 말하는 미추적 파일과 다를 수 있습니다.",
  },
  index_conflicts: {
    title: "해결하지 않은 충돌이 있습니다",
    description: "Git 인덱스에 충돌 항목이 남아 있습니다. 작업 내용을 확인하십시오.",
  },
  index_paths_unknown: {
    title: "Git 인덱스를 확인하지 못했습니다",
    description: "읽기에 실패했거나, 한도를 넘었거나, 지원하지 않는 경로가 있습니다. 작업 트리의 상태를 알 수 없습니다.",
    unknown: true,
  },
  worktree_stat_observed: {
    title: "추적하는 파일을 인덱스와 비교했습니다",
    description: "크기, 종류, 시각만 비교했습니다. 이것이 같아도 내용이 같다는 뜻은 아닙니다.",
  },
  worktree_stat_changes: {
    title: "추적하는 파일이 인덱스와 다릅니다",
    description: "크기, 종류, 시각이 다르거나 없어진 파일이 있습니다. 내용이 바뀌었다고 확정한 것은 아닙니다. 작업 내용을 확인하십시오.",
  },
  worktree_stat_unknown: {
    title: "추적하는 파일의 일부를 비교하지 못했습니다",
    description: "링크, 접근 실패, 특수한 인덱스 항목, 조회 한도 때문입니다. 다른 점은 그대로 유효합니다.",
    unknown: true,
  },
  untracked_files: {
    title: "Git 에 넣지 않은 파일이 있습니다",
    description: "저장소의 무시 규칙을 적용해도 남는 파일입니다. 사용자 전역의 무시 규칙과 분석한 뒤의 변경은 보지 않았습니다.",
  },
  ignore_rules_observed: {
    title: "저장소의 무시 규칙을 적용했습니다",
    description: "저장소의 .gitignore 와 info/exclude 를 적용했습니다. 전역의 무시 규칙은 보지 않았습니다.",
  },
  ignore_unknown: {
    title: "저장소의 무시 규칙을 확인하지 못했습니다",
    description: "Git 에 넣지 않은 파일의 수에 무시한 파일도 들어 있을 수 있습니다.",
    unknown: true,
  },
  git_operation_locked: {
    title: "Git 작업의 잠금 파일이 있습니다",
    description: "Git 작업이 진행 중일 수 있습니다. 끝났다고 짐작하지 말고 확인하십시오.",
  },
  git_lock_unknown: {
    title: "Git 작업의 잠금을 모두 확인하지 못했습니다",
    description: "잠금이 없다고 판단할 수 없습니다.",
    unknown: true,
  },
  status_unknown: {
    title: "파일의 내용은 비교하지 않았습니다",
    description: "크기와 시각, 저장소의 규칙만 보았습니다. 이것만으로 내용이 같은지, 지워도 되는지 판단할 수 없습니다.",
    unknown: true,
  },
};

function observedAt(value: string | number): string {
  const time = new Date(value);
  return Number.isNaN(time.getTime()) ? String(value) : time.toLocaleString("ko-KR");
}

export function StorageProtections({ reasons }: { reasons: readonly Reason[] }) {
  if (reasons.length === 0) return null;
  const isUnknown = ({ code }: Reason) => REASONS[code]?.unknown === true;
  const unknown = reasons.filter(isUnknown).length, found = reasons.length - unknown;
  return <details className="storage-protections" data-testid="storage-protections">
    <summary>{[found > 0 && `지우기 전에 확인할 점 ${found}개`, unknown > 0 && `확인하지 못한 점 ${unknown}개`].filter(Boolean).join(" · ")}</summary>
    <ul>{[...reasons].sort((a, b) => Number(isUnknown(a)) - Number(isUnknown(b))).map((reason, index) => {
      const known = REASONS[reason.code];
      return <li key={index} data-reason={reason.code}><details>
        <summary>{known?.title ?? "그 밖에 확인할 점이 있습니다"}</summary>
        {known && <p>{known.description}</p>}
        <p className="muted">{reason.detail && <>근거: {reason.detail} · </>}{observedAt(reason.observed_at)} 에 봄</p>
      </details></li>;
    })}</ul>
  </details>;
}
