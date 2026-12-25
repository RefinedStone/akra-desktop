import { canCreatePullRequest, canPush } from "./branchPublish";
import type { WorkingTree } from "./WorkingTreePanel";

const LABELS = { review: "검토", commit: "커밋", push: "push", pr: "PR", checks: "CI", merge: "병합" } as const;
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

  const count = files.filter(file => !file.directory).length;
  const reviewed = tree.review.reviewed.size;
  const pushed = !!summary?.remoteBranch && summary.hasUnpushedCommits === false;
  const checks = sameHead ? pr?.checks : null;
  const done: Record<DeliveryStepId, boolean> = {
    review: !truncated && reviewed === count,
    commit: !dirty,
    push: merged || pushed,
    pr: Boolean(pr),
    checks: merged || checks === "SUCCESS",
    merge: merged,
  };
  const ids = Object.keys(LABELS) as DeliveryStepId[];
  const failed = !merged && checks === "FAILURE";
  const nextId = failed ? "checks" : ids.find(id => !done[id]);
  const steps = ids.map((id): Step => ({
    id,
    label: id === "review" && count > 0 ? `검토 ${reviewed}/${count}${truncated ? "+" : ""}` :
      id === "pr" && pr ? `PR #${pr.number}` : id === "checks" && failed ? "CI 실패" : LABELS[id],
    state: done[id] ? "done" : id !== nextId ? "todo" : failed ? "blocked" : "active",
  }));
  return {
    steps, next: steps.find(step => step.id === nextId), pr, pushAvailable: pushAvailable && !summary?.remoteAhead,
    prAvailable: Boolean(summary && canCreatePullRequest(summary)),
  };
}
