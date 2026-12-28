import { isConflictStatus } from "../../shared/gitChange";
import { t } from "../../shared/i18n";
import { canCreatePullRequest, canPush } from "./branchPublish";
import type { WorkingTree } from "./WorkingTreePanel";

const LABELS = { review: t("conversation.stepReview"), branch: t("conversation.stepBranch"), commit: t("conversation.commit"), push: "push", pr: "PR", comments: t("conversation.stepComments"), checks: "CI", merge: t("conversation.stepMerge") } as const;
type DeliveryStepId = keyof typeof LABELS;
type Step = { readonly id: DeliveryStepId; readonly label: string; readonly state: "done" | "active" | "blocked" | "todo" };

export function deliveryProgress(tree: WorkingTree) {
  if (tree.panel.phase !== "loaded" || !tree.panel.result.ok) return null;
  const { branch, files, truncated } = tree.panel.result;
  const summary = tree.branch.phase === "loaded" && tree.branch.summary.ok && tree.branch.summary.branch === branch
    ? tree.branch.summary : null;
  const pushAvailable = summary ? canPush(summary) : false;
  const dirty = files.length > 0 || truncated;
  const currentPr = summary?.pullRequest;
  const sameHead = !!summary?.headOid && summary.headOid === currentPr?.headOid;
  const merged = currentPr?.state === "MERGED" && sameHead && !dirty && !pushAvailable;
  const pr = currentPr?.state === "OPEN" || merged ? currentPr : null;
  if (!dirty && !summary?.commits.length && !pr) return null;
  // PR 을 받는 브랜치에서 할 일이 없으면 전달할 것도 없다. 그 브랜치를 다른 곳에 올리는 일은 사용자가 시작한다.
  if (summary?.landing && !dirty && !pushAvailable) return null;
  // PR 은 다른 브랜치에서 온다. 커밋하기 전에 옮기면 떠난 브랜치를 고칠 일이 없다.
  const needsBranch = summary !== null && (summary.branch === null || summary.landing === true);

  const count = files.filter(file => !file.directory).length;
  const reviewed = tree.review.reviewed.size;
  const pushed = !!summary?.remoteBranch && summary.hasUnpushedCommits === false;
  const checks = sameHead ? pr?.checks : null;
  // 고친 커밋이 이 PC 에 있으면 push 가 다음이다. 충돌한 PR 의 검사는 시작하지 않으므로 CI 보다 먼저 본다.
  const conflict = (sameHead || pushed) && !dirty && pr?.state === "OPEN" && pr.conflict === true;
  // 다른 곳에서 올린 커밋을 먼저 받아야 그 위에서 고친다. 버린 커밋이 섞였으면 받기 단추가 없다.
  const ahead = summary?.remoteAhead;
  const receiveFirst = conflict && !sameHead && !!ahead && (ahead.kind === "unfetched" || ahead.dropped === 0);
  // CI 를 기다리는 동안에도 할 수 있는 일이다. 모두 해결하면 단계가 사라진다.
  const openComments = pr?.state === "OPEN" ? pr.openComments : 0;
  const done: Record<DeliveryStepId, boolean> = {
    review: !truncated && reviewed === count,
    branch: !needsBranch,
    commit: !dirty,
    push: merged || pushed,
    pr: Boolean(pr),
    comments: !openComments,
    checks: merged || checks === "SUCCESS",
    merge: merged,
  };
  const ids = (Object.keys(LABELS) as DeliveryStepId[]).filter(id => id === "branch" ? needsBranch : id === "comments" ? !!openComments : id !== "checks" || !(sameHead && pr?.withoutChecks));
  // 충돌하기 전의 검사는 지금 할 일이 아니다. 충돌을 고치는 중에도 그렇다.
  const failed = !merged && checks === "FAILURE" && !pr?.conflict;
  // 합치다가 멈췄다. 충돌한 파일은 본 것으로 표시할 수 없으므로 검토를 기다리면 끝나지 않는다.
  const unmerged = files.some(file => isConflictStatus(file.status));
  const nextId = unmerged ? "commit" : conflict ? "merge" : failed ? "checks" : ids.find(id => !done[id]);
  const steps = ids.map((id): Step => ({
    id,
    label: id === "review" && count > 0 ? t("conversation.stepReviewCount", { done: reviewed, total: count, more: truncated ? "+" : "" }) :
      id === "pr" && pr ? `PR #${pr.number}` : id === "comments" ? t("conversation.stepCommentCount", { count: openComments! }) : id === "checks" && failed ? t("conversation.ciFailed") : (id === "merge" && conflict) || (id === "commit" && unmerged) ? t("conversation.conflict") : LABELS[id],
    state: done[id] ? "done" : id !== nextId ? "todo" : unmerged || conflict || failed ? "blocked" : "active",
  }));
  return {
    steps, next: steps.find(step => step.id === nextId), pr, sameHead, receiveFirst, needsBranch, pushAvailable: pushAvailable && !summary?.remoteAhead,
    prAvailable: Boolean(summary && canCreatePullRequest(summary)),
  };
}
