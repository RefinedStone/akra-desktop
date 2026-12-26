import type { GitBranchSummary, ReturnToBaseResult } from "../../shared/bridge";
import type { WorkingTree } from "./WorkingTreePanel";

/** 병합된 브랜치를 떠나 갈 브랜치이다. 커밋하지 않은 변경이 있으면 없다. 새 파일은 그대로 남으므로 막지 않는다. */
export function returnBase(tree: WorkingTree): string | undefined {
  const status = tree.panel.phase === "loaded" ? tree.panel.result : null;
  const summary: GitBranchSummary | null = tree.branch.phase === "loaded" ? tree.branch.summary : null;
  return status?.ok && summary?.ok && status.branch === summary.branch && !status.truncated && status.files.every((file) => file.untracked) ? summary.returnTo : undefined;
}

export function returnedMessage(base: string, { updated, warning }: Extract<ReturnToBaseResult, { ok: true }>): string {
  const done = updated ? `폴더를 최신 ${base} 브랜치로 되돌렸습니다.`
    : `폴더를 ${base} 브랜치로 되돌렸습니다. 이 PC 에만 있는 커밋이 있어서 원격의 새 커밋은 받지 않았습니다.`;
  return warning ? `${done} git 의 경고: ${warning}` : done;
}
