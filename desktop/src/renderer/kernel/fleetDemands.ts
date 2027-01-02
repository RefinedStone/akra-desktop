// 현황판의 할 일을 한 목록으로 모은다 (plan 53). 커널의 확인 항목, 답하지 않은 승인과 질문, 확인할 목표를 급한 순서로 놓는다.
import { t } from "../../shared/i18n";
import type { AttentionCause, AttentionItem } from "../../shared/kernel-protocol/generated";
import { answersWithDecision, type PendingApproval } from "../conversation/approvals";
import type { WorkspaceFolder } from "../session/desktopStore";
import { attentionKey, type Goal } from "../session/goalControl";
import { allThreads, asksPerson, threadMark, type ListedThread, type ThreadMarkSource } from "../sidebar/threadStatus";

/** 답이 없으면 일이 멈춰 있는 것이 먼저이고, 급하지 않은 제안이 마지막이다. */
export const FLEET_GROUPS = [
  { id: "stopped", title: t("kernel.groupStopped") },
  { id: "check", title: t("kernel.groupCheck") },
  { id: "offer", title: t("kernel.groupOffer") },
] as const;
type FleetGroup = (typeof FLEET_GROUPS)[number]["id"];

const GROUP: Record<AttentionCause, FleetGroup> = {
  approval_pending: "stopped", issue_decision_pending: "stopped", task_awaiting_user: "stopped", auto_follow_paused: "stopped",
  turn_failed: "check", turn_interrupted: "check", turn_lost: "check", pr_validation_blocked: "check", pr_validation_failed: "check",
  criteria_not_met: "check", evidence_stale: "check", planning_invalid: "check",
  task_proposed: "offer", pr_creation_offered: "offer",
};

/** 저장소 하나의 확인 항목이다. */
export interface RepositoryItems { workspace: string; kernel: string; items: readonly AttentionItem[] }

interface DemandBase { key: string; group: FleetGroup; workspace: string | null }
export type FleetDemand = DemandBase & (
  | { kind: "item"; workspace: string; kernel: string; item: AttentionItem; thread: ListedThread | null }
  | { kind: "approval"; workspace: string; approval: PendingApproval; thread: ListedThread }
  | { kind: "question"; workspace: string; thread: ListedThread; terminal?: "approval" | "question" }
  | { kind: "failure"; workspace: string; thread: ListedThread }
  | { kind: "goal"; goal: Goal }
);

export interface FleetSources {
  folders: readonly WorkspaceFolder[];
  marks: ThreadMarkSource;
  goals: readonly Goal[];
  /** 연결된 저장소가 앞이다. 폴더 둘이 커널 하나를 함께 쓰면 앞의 것만 센다. */
  repositories: readonly RepositoryItems[];
}

export function fleetDemands({ folders, marks, goals, repositories }: FleetSources): FleetDemand[] {
  const threads = new Map(allThreads(folders).map((thread) => [thread.id, thread]));
  const waiting = new Set<string>();
  const demands: FleetDemand[] = [];
  for (const approval of marks.pendingApprovals) {
    const thread = threads.get(approval.threadId);
    if (!thread || !answersWithDecision(approval.kind)) continue;
    waiting.add(thread.id);
    demands.push({ kind: "approval", key: `approval ${JSON.stringify([approval.requestId, approval.turnId, approval.itemId])}`, group: "stopped", workspace: thread.cwd, approval, thread });
  }
  const covered = new Set<string>();
  const kernels = new Set<string>();
  for (const { workspace, kernel, items } of repositories) {
    if (kernels.has(kernel)) continue;
    kernels.add(kernel);
    for (const item of items) {
      const threadId = item.subject.kind === "thread" ? item.subject.id : null;
      if (threadId) covered.add(threadId);
      // 같은 대화의 승인은 명령과 단추가 있는 줄 하나로 보인다.
      if (threadId && item.cause === "approval_pending" && waiting.has(threadId)) continue;
      demands.push({ kind: "item", key: `item ${kernel} ${item.id}`, group: GROUP[item.cause] ?? "check", workspace, kernel, item, thread: threadId ? threads.get(threadId) ?? null : null });
    }
  }
  for (const thread of threads.values()) {
    const asks = asksPerson(thread.id, marks)
      || marks.pendingApprovals.some((approval) => approval.threadId === thread.id && !answersWithDecision(approval.kind));
    const state = marks.terminals?.[thread.id];
    // 터미널의 Claude Code 가 기다린다. 답은 그 터미널에서만 한다.
    const terminal = state === "approval" || state === "question" ? state : undefined;
    if (asks || terminal) demands.push({ kind: "question", key: `question ${thread.id}`, group: "stopped", workspace: thread.cwd, thread, ...(!asks && terminal && { terminal }) });
    else if (!covered.has(thread.id) && threadMark(thread, marks) === "failed") demands.push({ kind: "failure", key: `failure ${thread.id}`, group: "check", workspace: thread.cwd, thread });
  }
  for (const goal of goals) if (attentionKey(goal)) demands.push({ kind: "goal", key: `goal ${goal.id}`, group: "stopped", workspace: null, goal });
  return demands;
}

/** 작업 중인 대화와 읽을 대화이다. 할 일이 있어도 돌고 있으면 함께 보인다. */
export function fleetFollows(folders: readonly WorkspaceFolder[], marks: ThreadMarkSource, mark: "running" | "unread"): ListedThread[] {
  return allThreads(folders).filter((thread) => threadMark(thread, marks) === mark);
}
