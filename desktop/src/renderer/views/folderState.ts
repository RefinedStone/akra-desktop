import { t } from "../../shared/i18n";
import type { WorkingTree } from "../conversation/WorkingTreePanel";

/** 폴더에서 새 일을 시작하기 전에 알아야 할 것이다. 아직 읽는 중이면 빈 목록이고, git 저장소가 아니면 null 이다. */
export function folderState({ panel, branch }: Pick<WorkingTree, "panel" | "branch">): string[] | null {
  if (panel.phase === "failed" || (panel.phase === "loaded" && !panel.result.ok)) return null;
  if (panel.phase !== "loaded" || !panel.result.ok) return [];
  const { files, truncated } = panel.result, added = files.filter((file) => file.untracked).length, changed = files.length - added;
  const summary = branch.phase === "loaded" && branch.summary.ok && branch.summary.branch === panel.result.branch ? branch.summary : null;
  const pr = summary?.pullRequest, ahead = summary?.remoteAhead;
  return [
    panel.result.branch ?? t("views.noBranch"),
    ...(pr?.state === "MERGED" && pr.headOid === summary?.headOid ? [t("views.prMerged", { number: pr.number })] : []),
    ...(changed > 0 ? [truncated ? t("views.changedFilesMore", { count: changed }) : t("views.changedFiles", { count: changed })] : []),
    ...(added > 0 ? [truncated ? t("views.newFilesMore", { count: added }) : t("views.newFiles", { count: added })] : []),
    ...(ahead?.kind === "commits" && ahead.dropped === 0 ? [t("views.remoteCommits", { count: ahead.count })] : []),
  ];
}
