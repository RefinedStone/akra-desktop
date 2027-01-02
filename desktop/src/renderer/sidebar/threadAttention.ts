import { t } from "../../shared/i18n";
import type { AttentionItem } from "../../shared/kernel-protocol/generated";
import { asksPermission } from "../conversation/approvals";
import { withoutSetup } from "../conversation/commandText";
import { allThreads, threadMark, type ListedThread, type ThreadMark, type ThreadMarkSource } from "./threadStatus";
import type { WorkspaceFolder } from "../session/desktopStore";

export const ATTENTION_GROUPS = [
  { id: "mine", title: t("sidebar.groupMine") },
  { id: "read", title: t("sidebar.groupRead") },
  { id: "working", title: t("sidebar.groupWorking") },
  { id: "rest", title: t("sidebar.groupRest") },
] as const;

type Group = (typeof ATTENTION_GROUPS)[number]["id"];
/** `reason` 은 할 일이나 요약이다. 알릴 것이 없으면 비어 있다. */
export type AttentionThread = { thread: ListedThread; mark: ThreadMark; group: Group; reason: string };

const FALLBACK: Record<ThreadMark, { group: Group; reason: string }> = {
  approval: { group: "mine", reason: t("sidebar.awaitingApproval") },
  question: { group: "mine", reason: t("sidebar.awaitingAnswer") },
  failed: { group: "mine", reason: t("sidebar.turnFailed") },
  unread: { group: "read", reason: t("sidebar.unread") },
  running: { group: "working", reason: t("sidebar.working") },
  idle: { group: "rest", reason: "" },
};

const IN_TERMINAL: Partial<Record<ThreadMark, string>> = { approval: t("sidebar.terminalApproval"), question: t("sidebar.terminalAnswer"), running: t("sidebar.terminalRunning") };

/** 이어서 할 순서이다: 내 차례, 읽을 것, 작업 중, 나머지. 묶음 안에서는 최근 것이 앞이다. */
export function resumeOrder<Row extends AttentionThread>(rows: readonly Row[]): Row[] {
  return ATTENTION_GROUPS.flatMap((group) => rows.filter((row) => row.group === group.id));
}

export function attentionThreads(
  folders: readonly WorkspaceFolder[],
  marks: ThreadMarkSource,
  items: readonly AttentionItem[],
): AttentionThread[] {
  const reasons = new Map<string, string>();
  for (const item of items) {
    if (item.subject.kind === "thread" && !reasons.has(item.subject.id)) reasons.set(item.subject.id, item.summary);
  }
  const approvals = new Map<string, (typeof marks.pendingApprovals)[number]>();
  for (const approval of marks.pendingApprovals) {
    // 표시가 승인이면 이유도 승인의 것이다. 질문이 함께 있을 수 있다.
    const known = approvals.get(approval.threadId);
    if (!known || (!asksPermission(known) && asksPermission(approval))) approvals.set(approval.threadId, approval);
  }
  return allThreads(folders).map(thread => {
    const mark = threadMark(thread, marks);
    const approval = approvals.get(thread.id);
    const reason = reasons.get(thread.id);
    const fallback = FALLBACK[mark];
    if (approval) {
      const asked = approval.questions?.[0]?.question ?? approval.elicitation?.message;
      const detail = asked ?? (approval.command ? withoutSetup(approval.command) : approval.tool?.name ?? approval.reason);
      if (detail) {
        const label = asksPermission(approval) ? t("sidebar.approvalNeeded") : t("sidebar.answerNeeded");
        return { thread, mark, group: "mine", reason: label + " · " + detail };
      }
    }
    if (reason) return { thread, mark, group: "mine", reason };
    if (marks.terminals?.[thread.id] === mark) return { thread, mark, ...fallback, reason: IN_TERMINAL[mark]! };
    if (mark === "running" && marks.elsewhereThreadIds?.includes(thread.id)) return { thread, mark, ...fallback, reason: t("sidebar.workingElsewhere") };
    const recap = mark === "idle" || mark === "unread" ? thread.recap : undefined;
    return { thread, mark, ...fallback, ...(recap ? { reason: recap } : {}) };
  });
}
