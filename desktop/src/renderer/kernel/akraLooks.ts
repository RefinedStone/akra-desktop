// Akra 패널의 계산이다 (plan 61). 커널의 값을 "확인할 것", "하는 중", "다음 작업" 으로 나눈다. 한 가지 일은 한 곳에만 둔다. 순수 함수이다.
import { t } from "../../shared/i18n";
import type { AttentionItem, ParallelAgent, ParallelMergeItem, ParallelPrValidation, PlanningTask, SkippedPlanningTask, ThreadActivity } from "../../shared/kernel-protocol/generated";
import { attentionCauseText } from "./attentionWords";
import type { KernelView } from "./kernelConnection";
import { PR_VALIDATION_PHASE, workerStatus, type WorkerStatus } from "./workerStatus";

/** 줄을 누르면 여는 곳이다. */
export type LookTarget =
  | { kind: "thread"; id: string }
  | { kind: "task"; id: string }
  | { kind: "tasks" }
  | { kind: "url"; url: string }
  | { kind: "item"; item: AttentionItem };

export interface AkraLook {
  key: string;
  title: string;
  text: string;
  /** 실패이다. 아니면 사람을 기다리는 것이다. */
  bad: boolean;
  source: AttentionItem["subject"]["kind"] | "worker";
  /** 이 줄에서 완료 기준을 펼칠 작업이다. 한 작업은 한 줄에서만 펼친다. */
  taskId?: string;
  /** 완료 기준을 통과하지 못한 줄이다. 화면이 실패의 수를 알면 그 수를 적는다. */
  unmet?: true;
  action: string;
  target: LookTarget | null;
  /** 이 줄에서 바로 정하는 PR 등록 제안이다. */
  offer?: AttentionItem;
}

export interface AkraWork {
  /** 확인할 것을 읽었는가. 읽지 못했으면 "없다" 고 하지 않는다. */
  known: "known" | "failed" | "reading";
  looks: readonly AkraLook[];
  /** `taskId` 는 이 줄에서 완료 기준을 펼칠 작업이다. 확인할 것이 이미 펼치는 작업이면 없다. */
  workers: readonly { agent: ParallelAgent; taskId?: string }[];
  talks: readonly ThreadActivity[];
  merging: readonly ParallelMergeItem[];
  /** 사람이 볼 것이 없는, 진행 중인 PR 검증이다. */
  validation: ParallelPrValidation | null;
  tasks: readonly PlanningTask[];
  skipped: readonly SkippedPlanningTask[];
}

const BAD: ReadonlySet<AttentionItem["cause"]> = new Set(["criteria_not_met", "turn_failed", "turn_lost", "pr_validation_failed", "planning_invalid"]);
const TURN_ENDED: ReadonlySet<AttentionItem["cause"]> = new Set(["turn_failed", "turn_interrupted", "turn_lost"]);
const STOPPED: ReadonlySet<WorkerStatus> = new Set(["failed", "blocked", "unknown"]);
const PR_STUCK: ReadonlySet<ParallelPrValidation["state"]> = new Set(["blocked", "failed"]);

const words = (cause: AttentionItem["cause"]) => attentionCauseText(cause).replace(/\.$/, "");
const joined = (...parts: readonly (string | null | undefined)[]) => parts.filter(Boolean).join(" · ");

export function akraWork(
  { attentionItems, attentionFailed, threads, parallel, planning }: Pick<KernelView, "attentionItems" | "attentionFailed" | "threads" | "parallel" | "planning">,
  threadTitle: (threadId: string) => string | undefined,
): AkraWork {
  const supervisor = parallel?.supervisor;
  const agents = supervisor?.agents ?? [];
  const stopped = agents.filter((agent) => STOPPED.has(workerStatus(agent.state)));
  const validation = supervisor?.pr_validation ?? null;
  const titleOf = (threadId: string) => threadTitle(threadId) ?? agents.find((agent) => agent.thread_id === threadId)?.task_title ?? threadId;
  const taskTitle = (taskId: string) =>
    [...(planning?.active_tasks ?? []), ...(planning?.skipped_tasks ?? []), ...(planning?.proposed_tasks ?? [])].find((task) => task.task_id === taskId)?.title
    ?? agents.find((agent) => agent.task_id === taskId)?.task_title;

  // 승인을 기다리는 작업자의 작업은 이 줄에만 있다. 그래서 완료 기준도 이 줄에서 펼친다.
  const approval = (threadId: string, summary: string): AkraLook => ({
    key: `approval:${threadId}`, title: titleOf(threadId), text: t("kernel.approvalWaits", { summary }), bad: false, source: "thread",
    taskId: agents.find((agent) => agent.thread_id === threadId)?.task_id ?? undefined, action: t("common.openConversation"), target: { kind: "thread", id: threadId },
  });
  const pullRequest = (number: string, cause: AttentionItem["cause"], reason: string, item?: AttentionItem): AkraLook => {
    const known = validation && String(validation.pull_request_number) === number ? validation : null;
    return {
      key: `pull_request:${number}`, title: `PR #${number}`, text: joined(words(cause), known && known.phase !== "blocked" && known.phase !== "failed" ? PR_VALIDATION_PHASE[known.phase] : null, reason),
      bad: BAD.has(cause), source: "pull_request", action: t("kernel.openPr"), target: known ? { kind: "url", url: known.url } : item ? { kind: "item", item } : null,
    };
  };
  const fromItem = (item: AttentionItem): AkraLook => {
    const { id, cause, subject, summary } = item;
    const base = { key: id, title: summary, text: words(cause), bad: BAD.has(cause), source: subject.kind };
    if (cause === "pr_creation_offered") return { ...base, action: "", target: null, offer: item };
    switch (subject.kind) {
      case "thread": return cause === "approval_pending" ? approval(subject.id, summary) : { ...base, title: titleOf(subject.id), action: t("common.openConversation"), target: { kind: "thread", id: subject.id } };
      // 전달을 막은 항목의 요약은 작업마다 같은 영어 글이다. 이름을 모르면 작업의 id 로 구별한다.
      case "task": return { ...base, title: taskTitle(subject.id) ?? (cause === "task_awaiting_user" ? summary : subject.id), taskId: subject.id, ...(cause === "criteria_not_met" ? { unmet: true } : {}), action: cause === "task_awaiting_user" ? t("kernel.answer") : t("kernel.openTask"), target: { kind: "task", id: subject.id } };
      case "pull_request": return pullRequest(subject.id, cause, summary, item);
      case "issue_decision": return { ...base, action: t("kernel.openIssue"), target: { kind: "item", item } };
      // 저장소의 문제이다. 커널의 요약은 영어 상수이므로 이유를 제목으로 쓴다.
      case "repository": return { ...base, title: base.text, text: (cause === "planning_invalid" ? planning?.failure_reason : planning?.auto_follow_pause_reason) ?? "", action: t("kernel.editTasks"), target: { kind: "tasks" } };
    }
  };

  const looks: AkraLook[] = [];
  const add = (look: AkraLook) => {
    if (!looks.some((each) => each.key === look.key)) looks.push(look);
  };
  // 승인은 대화의 사건이 먼저 알린다. 확인 항목을 읽지 못한 때에도 보인다.
  for (const { thread_id, approval: asked } of threads) if (asked) add(approval(thread_id, asked.summary));
  for (const item of attentionItems ?? []) {
    // 제안은 막힌 일이 아니다. 작업 아래에 수만 적는다. 멈춘 작업자의 턴 실패는 작업자의 줄이 말한다.
    if (item.cause === "task_proposed" || (TURN_ENDED.has(item.cause) && stopped.some((agent) => agent.thread_id === item.subject.id))) continue;
    add(fromItem(item));
  }
  if (validation && PR_STUCK.has(validation.state)) {
    add(pullRequest(String(validation.pull_request_number), validation.state === "failed" ? "pr_validation_failed" : "pr_validation_blocked", validation.blocker ?? validation.reason));
  }
  for (const agent of stopped) {
    const target: LookTarget | null = agent.thread_id ? { kind: "thread", id: agent.thread_id } : agent.task_id ? { kind: "task", id: agent.task_id } : null;
    const status = workerStatus(agent.state);
    add({
      key: `worker:${agent.agent_id}:${agent.slot_id}`, title: agent.task_title, source: "worker", bad: status === "failed", ...(agent.task_id ? { taskId: agent.task_id } : {}),
      text: joined(status === "unknown" ? t("kernel.workerUnknown") : t("kernel.workerStopped"), agent.summary), action: target?.kind === "task" ? t("kernel.openTask") : t("common.openConversation"), target,
    });
  }
  looks.sort((a, b) => Number(b.key.startsWith("approval:")) - Number(a.key.startsWith("approval:")));

  // 승인을 기다리는 작업자는 "확인할 것" 에 있다.
  const askedThreads = new Set(looks.flatMap((look) => look.key.startsWith("approval:") && look.target?.kind === "thread" ? look.target.id : []));
  const workers = agents.filter((agent) => !stopped.includes(agent) && !(agent.thread_id && askedThreads.has(agent.thread_id)));
  const busyTasks = new Set([...looks.map((look) => look.taskId), ...agents.map((agent) => agent.task_id)]);
  // 한 작업의 기준은 한 줄에서만 펼친다: 작업의 줄이 먼저이고, 없으면 첫 줄이다.
  const claimed = new Map<string, AkraLook>();
  for (const look of [...looks.filter((each) => each.source === "task"), ...looks]) if (look.taskId && !claimed.has(look.taskId)) claimed.set(look.taskId, look);
  const agentThreads = new Set(agents.map((agent) => agent.thread_id));
  return {
    known: attentionItems !== null ? "known" : attentionFailed ? "failed" : "reading",
    looks: looks.map((look) => look.taskId && claimed.get(look.taskId) !== look ? { ...look, taskId: undefined } : look),
    workers: workers.map((agent) => agent.task_id && !claimed.has(agent.task_id) ? { agent, taskId: agent.task_id } : { agent }),
    talks: threads.filter((activity) => !askedThreads.has(activity.thread_id) && !agentThreads.has(activity.thread_id)),
    merging: supervisor?.merge_queue ?? [],
    validation: validation && !PR_STUCK.has(validation.state) ? validation : null,
    tasks: planning?.active_tasks.filter((task) => !busyTasks.has(task.task_id)) ?? [],
    skipped: planning?.skipped_tasks.filter((task) => !busyTasks.has(task.task_id)) ?? [],
  };
}
