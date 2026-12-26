import type { WorkingTree } from "../conversation/WorkingTreePanel";

/** 폴더에서 새 일을 시작하기 전에 알아야 할 것이다. 아직 읽는 중이면 빈 목록이고, git 저장소가 아니면 null 이다. */
export function folderState({ panel, branch }: Pick<WorkingTree, "panel" | "branch">): string[] | null {
  if (panel.phase === "failed" || (panel.phase === "loaded" && !panel.result.ok)) return null;
  if (panel.phase !== "loaded" || !panel.result.ok) return [];
  const { files, truncated } = panel.result, added = files.filter((file) => file.untracked).length, changed = files.length - added;
  const summary = branch.phase === "loaded" && branch.summary.ok && branch.summary.branch === panel.result.branch ? branch.summary : null;
  const pr = summary?.pullRequest, ahead = summary?.remoteAhead;
  return [
    panel.result.branch ?? "브랜치 없음",
    ...(pr?.state === "MERGED" && pr.headOid === summary?.headOid ? [`PR #${pr.number} 병합됨`] : []),
    ...(changed > 0 ? [`바뀐 파일 ${changed}개${truncated ? " 이상" : ""}`] : []),
    ...(added > 0 ? [`새 파일 ${added}개${truncated ? " 이상" : ""}`] : []),
    ...(ahead?.kind === "commits" && ahead.dropped === 0 ? [`원격에 새 커밋 ${ahead.count}개`] : []),
  ];
}
