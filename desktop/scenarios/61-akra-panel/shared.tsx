// 세 시안이 같이 쓰는 것이다. 값은 제품의 저장소에서 읽는다. 단추는 숨긴 제품 패널의 같은 단추를 누르므로 실제로 움직인다.
import type { ReactNode } from "react";

import type { AttentionItem, ParallelAgent, PlanningTask } from "../../src/renderer/kernel/protocol";
import { attentionCauseText } from "../../src/renderer/kernel/attentionWords";
import { TaskCriteriaList } from "../../src/renderer/kernel/TaskEvidenceView";
import { criterionOutcome } from "../../src/renderer/kernel/taskList";
import { parallelNotice } from "../../src/renderer/kernel/parallelNotice";
import { MERGE_STEP, workerStatus } from "../../src/renderer/kernel/workerStatus";
import { useDesktopStore } from "../../src/renderer/session/desktopStore";
import { openPanel, toast } from "../../src/renderer/session/uiStore";
import "./akraPanel.css";

const press = (selector: string) => document.querySelector<HTMLElement>(selector)?.click();
export const openThread = (id: string) => press(`.sidebar [data-thread-id="${id}"]`);
export const editTasks = () => press('.ap-product [data-testid="kernel-edit-tasks"]');
/** 제품은 작업 편집 창을 그 작업으로 연다. 답을 기다리는 작업은 제품 패널의 목록에 없으므로 창을 연 뒤에 고른다. */
export function openTask(id: string) {
  editTasks();
  const until = Date.now() + 3_000;
  const pick = () => { const row = document.querySelector<HTMLElement>(`[data-testid="task-editor-row"][data-task-id="${id}"]`); if (row) row.click(); else if (Date.now() < until) setTimeout(pick, 50); };
  pick();
}
export const toggleParallel = () => press('.ap-product [data-testid="kernel-parallel-control"]');
const openPullRequest = () => press('.ap-product [data-testid="kernel-pr-validation"] .work-link');

/** 확인할 것 하나이다: 커널의 확인 항목이거나, 멈춘 워커이다. */
export interface Look { key: string; title: string; text: string; taskId?: string; action: string; open(): void; bad: boolean }

const BAD = new Set(["criteria_not_met", "turn_failed", "pr_validation_failed", "planning_invalid"]);
function fromAttention({ id, cause, subject, summary }: AttentionItem, approval: string | undefined): Look {
  const text = approval ? `명령 승인 대기 · ${approval}` : attentionCauseText(cause).replace(/\.$/, "");
  const base = { key: id, title: summary, text, bad: BAD.has(cause) };
  if (subject.kind === "thread") return { ...base, action: "대화 열기", open: () => openThread(subject.id) };
  if (subject.kind === "pull_request") return { ...base, action: "PR 열기", open: openPullRequest };
  if (subject.kind === "issue_decision") return { ...base, action: "이슈 열기", open: () => openPanel("issues") };
  // 저장소의 문제(작업 목록을 읽을 수 없음, 자동 후속 멈춤)이다. 커널의 요약은 영어이므로 이유를 제목으로 쓴다.
  if (subject.kind === "repository") return { ...base, title: text, text: "", action: "작업 편집", open: editTasks };
  return { ...base, taskId: subject.id, action: cause === "task_awaiting_user" ? "답하기" : "작업 열기", open: () => openTask(subject.id) };
}

export function useAkra() {
  const kernel = useDesktopStore((state) => state.kernel);
  const folders = useDesktopStore((state) => state.folders);
  const title = (id: string) => folders.flatMap((folder) => folder.threads).find((thread) => thread.id === id)?.title ?? id;
  const agents = kernel.parallel?.supervisor?.agents ?? [];
  const stopped = agents.filter((agent) => ["failed", "blocked", "unknown"].includes(workerStatus(agent.state)));
  const looks: Look[] = [
    // 제안은 막힌 것이 아니다. 작업의 아래에 수만 적는다.
    ...(kernel.attentionItems ?? []).filter((item) => item.cause !== "task_proposed").map((item) => fromAttention(item, item.cause === "approval_pending" ? kernel.threads.find((each) => each.thread_id === item.subject.id)?.approval?.summary : undefined)),
    ...stopped.map((agent) => ({ key: agent.agent_id, title: agent.task_title, text: `작업자가 멈춤 · ${agent.summary}`, bad: true,
      action: agent.thread_id ? "대화 열기" : "작업 열기", open: () => { if (agent.thread_id) openThread(agent.thread_id); else editTasks(); } })),
  ];
  // 워커의 대화는 워커의 줄에 있다. 같은 일을 두 번 적지 않는다.
  // 승인을 기다리는 워커는 "확인할 것" 에 있다.
  const asked = new Set(kernel.threads.filter((each) => each.approval).map((each) => each.thread_id));
  const working = agents.filter((agent) => !stopped.includes(agent) && !(agent.thread_id && asked.has(agent.thread_id)));
  const merging = kernel.parallel?.supervisor?.merge_queue ?? [];
  const talks = kernel.threads.filter((each) => each.running && !each.approval && !agents.some((agent) => agent.thread_id === each.thread_id));
  // 읽지 못한 것과 없는 것을 구별한다.
  const known = kernel.attentionItems !== null ? "known" as const : kernel.attentionFailed ? "failed" as const : "reading" as const;
  return { kernel, title, known, looks, working, talks, merging, planning: kernel.planning, supervisor: kernel.parallel?.supervisor ?? null, control: kernel.parallelControl };
}
export type Akra = ReturnType<typeof useAkra>;

/** 완료 기준의 요약이다. 지금 값이 아니면 그렇다고 적고, 실패의 수를 말하지 않는다. 기준이 없으면 비운다. */
export function criteriaCount({ planning, kernel }: Akra, taskId: string): { text: string; total: number; failed: number } | null {
  const evidence = planning?.task_evidence, found = evidence?.tasks.find((each) => each.scope.task_id === taskId);
  if (evidence?.unavailable || found?.unavailable) return { text: "기준 확인 불가", total: 0, failed: 0 };
  if (!found?.criteria.length) return null;
  const tones = found.criteria.map((each) => criterionOutcome(each).tone), text = `기준 ${tones.filter((tone) => tone === "confirmed" || tone === "waived").length}/${tones.length}`;
  const freshness = kernel.planningEvidenceFreshness;
  return freshness === "current" ? { text, total: tones.length, failed: tones.filter((tone) => tone === "failed").length }
    : { text: `${freshness === "refreshing" ? "확인 중" : "마지막 조회"}: ${text}`, total: tones.length, failed: 0 };
}

export function Criteria({ akra, taskId }: { akra: Akra; taskId: string }) {
  const refuse = () => toast("시안에서는 요청하지 않습니다.");
  return <TaskCriteriaList taskId={taskId} snapshot={akra.planning?.task_evidence} freshness={akra.kernel.planningEvidenceFreshness}
    onRequestVerification={async () => refuse()} onWaiveCriterion={async () => { refuse(); return "rejected"; }} />;
}

/** 확인할 것이 없을 때의 한 줄이다. 읽지 못했으면 없다고 하지 않는다. */
export function LookState({ akra }: { akra: Akra }) {
  if (akra.known === "known") return akra.looks.length > 0 ? null : <p className="ap-calm" data-testid="akra-calm">지금 확인할 것이 없습니다.</p>;
  return <p className={akra.known === "failed" ? "ap-calm warning" : "ap-calm"} role="status" data-testid="akra-unknown">
    {akra.known === "failed" ? "확인할 것을 읽지 못했습니다. 새로 고침을 누르세요." : "확인할 것을 읽는 중…"}</p>;
}

/** 제품 패널은 보이지 않게 둔다. 시안의 단추가 그 단추를 누른다. */
export function Frame({ children, product, foot }: { children: ReactNode; product: ReactNode; foot?: ReactNode }) {
  const { kernel } = useAkra();
  return <aside className="work-panel ap" data-testid="akra-variant">
    <div className="ap-product" hidden>{product}</div>
    <div className="work-header">
      <strong>Akra</strong><span className="muted">{kernel.workspace?.split("/").at(-1)}</span>
      <div className="work-actions"><button type="button" onClick={editTasks}>작업 편집</button>
        <button type="button" onClick={() => press('.ap-product [data-testid="kernel-edit-tasks"] + button')}>새로 고침</button></div>
    </div>
    <div className="work-scroll">{children}</div>
    {foot}
  </aside>;
}

export function Section({ title, count, children }: { title: string; count?: number; children: ReactNode }) {
  return <section className="ap-section"><h3>{title}{count !== undefined && <span className="muted"> {count}</span>}</h3>{children}</section>;
}

/** 확인할 것 한 줄이다. 현황판의 줄과 같은 모양이다. */
export function LookRow({ look, children, extra }: { look: Look; children?: ReactNode; extra?: ReactNode }) {
  return <li className="fleet-row" data-group={look.bad ? "check" : "stopped"} data-testid="akra-look">
    <span className="fleet-dot" aria-hidden />
    <div className="fleet-text"><button type="button" className="work-link fleet-title" onClick={look.open}>{look.title}</button>{look.text && <p>{look.text}</p>}</div>
    <div className="fleet-actions">{extra}<button type="button" onClick={look.open}>{look.action}</button></div>
    {children && <div className="ap-open">{children}</div>}
  </li>;
}

export function WorkingRows({ akra, agents = akra.working }: { akra: Akra; agents?: readonly ParallelAgent[] }) {
  return <ul className="ap-rows">
    {agents.map((agent: ParallelAgent) => <li key={agent.agent_id}>
      <button type="button" className="work-link" onClick={() => { if (agent.thread_id) openThread(agent.thread_id); }}>{agent.task_title}</button>
      <span className="muted">{agent.duration}</span><p className="muted">{agent.summary}</p>
    </li>)}
    {akra.talks.map((each) => <li key={each.thread_id}>
      <button type="button" className="work-link" onClick={() => openThread(each.thread_id)}>{akra.title(each.thread_id)}</button>
      <span className="muted">대화{each.auto_follow_active ? " · 자동 후속" : ""}</span>
    </li>)}
    {akra.merging.map((item) => <li key={item.branch}><span>{item.task_title}</span><span className="muted">병합 · {MERGE_STEP[item.state]}</span></li>)}
  </ul>;
}

export function TaskLine({ akra, task, badge }: { akra: Akra; task: Pick<PlanningTask, "task_id" | "title">; badge?: string }) {
  const count = criteriaCount(akra, task.task_id);
  return <><button type="button" className="work-link" data-testid="akra-task" onClick={() => openTask(task.task_id)}>{task.title}</button>
    <span className="muted">{[count?.text, badge].filter(Boolean).join(" · ")}</span></>;
}

export function Leftovers({ akra }: { akra: Akra }) {
  const proposed = akra.planning?.proposed_tasks.length ?? 0, skipped = akra.planning?.skipped_tasks.filter((each) => each.status !== "awaiting_user") ?? [];
  return <>
    {proposed > 0 && <p className="ap-note"><button type="button" className="work-link" onClick={editTasks}>받아들이지 않은 제안 {proposed}건</button></p>}
    {skipped.length > 0 && <details className="ap-note"><summary>제외된 작업 {skipped.length}건</summary>{skipped.map((each) => <p key={each.task_id} className="muted">{each.title}: {each.reason}</p>)}</details>}
  </>;
}

/** 병렬 실행 한 줄이다. 모르는 때에는 그 사실과 다시 읽는 법만 적는다. */
export function ParallelLine({ akra }: { akra: Akra }) {
  const { control, kernel, supervisor } = akra;
  const on = kernel.parallel?.enabled ?? false, pool = supervisor?.pool;
  const follow = kernel.autoFollow ? kernel.autoFollow.max_turns === 0 ? "자동 후속 꺼짐" : `자동 후속 ${kernel.autoFollow.paused ? "멈춤" : `최대 ${kernel.autoFollow.max_turns}턴`}` : null;
  const notice = supervisor?.notice ? parallelNotice(supervisor.notice) : null;
  const state = supervisor?.state === "recover" ? "복구 필요" : supervisor?.state === "prepare" ? "준비 중" : null;
  return <div className="ap-parallel" data-testid="akra-parallel">
    <span><strong>병렬 실행 {on ? "켜짐" : "꺼짐"}</strong>
      <span className="muted">{["", on && pool ? `자리 ${pool.configured}개 중 ${pool.running}개 실행` : on ? null : "준비된 작업이 저절로 시작되지 않습니다", state, follow].filter((each) => each !== null).join(" · ")}</span>
      {control.uncertain && <span className="warning"> · 결과를 모릅니다. 새로 고침으로 확인하세요.</span>}
      {control.error && !control.uncertain && <span className="error"> · {control.error}</span>}
      {notice && <span className="warning" title={notice.detail}> · {notice.text}</span>}</span>
    <button type="button" disabled={control.pending !== null || control.uncertain} onClick={toggleParallel}>{control.pending ? "요청 중…" : on ? "중단" : "시작"}</button>
  </div>;
}
