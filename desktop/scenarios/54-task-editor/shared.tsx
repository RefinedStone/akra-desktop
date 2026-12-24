// plan 54 의 시안이 같이 쓰는 값 처리와 조각이다. 시안마다 배치만 다르다. 읽기와 저장은 제품의 `TaskAuthoringController` 로 한다.
import { type ReactElement, type ReactNode, useEffect, useRef, useState } from "react";
import { askConfirm } from "../../src/renderer/design/askConfirm";
import { Icon } from "../../src/renderer/design/icons";
import { type TaskAuthoringController, type TaskListAnswer, type TaskResultAnswer, type TaskSaveOutcome, taskCriteriaError } from "../../src/renderer/kernel/taskAuthoring";
import type { TaskAcceptanceChannel, TaskAcceptanceCriterion, TaskFields } from "../../src/renderer/kernel/protocol";
import type { VariantProps } from "../../src/renderer/scenario/scenarioBridge";
import { EDIT_TASK, RESULT_TASK } from "./core";
import "./tasks.css";

interface EditorProps {
  workspace: string;
  source?: { text: string };
  initialTaskId?: string;
  controller: TaskAuthoringController;
  onClose(): void;
  onSaved(taskId: string, createdFromSource: boolean): void;
}
type Task = TaskListAnswer["tasks"][number];
type Status = NonNullable<TaskFields["status"]>;

const STATUS: Record<Status, string> = { awaiting_user: "답 필요", proposed: "제안", blocked: "막힘", in_progress: "진행 중", ready: "대기", done: "완료", cancelled: "취소" };
const ORDER = Object.keys(STATUS) as Status[];
const CHANNEL: Record<TaskAcceptanceChannel, string> = { command: "명령으로 확인", data: "데이터로 확인", http: "HTTP 로 확인", screen: "화면으로 확인" };
const RECIPE = { "": "Akra 가 직접 확인하지 않음", git_diff_check_v1: "Akra 가 diff 의 공백·충돌 표시를 확인", repo_snapshot_test_v1: "Akra 가 기대 파일과 결과를 비교", repo_git_grep_v1: "Akra 가 저장소가 정한 문자열을 확인", repo_declared_command_v1: "Akra 가 저장소가 정한 명령을 실행" };
const statusOf = (task: Task): Status => task.fields.status ?? "awaiting_user";
const isClosed = (task: Task) => statusOf(task) === "done" || statusOf(task) === "cancelled";
const messageOf = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause));

/** `null` 은 새 작업, `undefined` 는 고르지 않은 것이다. */
type Chosen = string | null | undefined;

export function useTasks({ stage, children }: VariantProps) {
  const { workspace, source, initialTaskId, controller, onClose, onSaved } = (children as ReactElement<EditorProps>).props;
  const draft = (): TaskFields => ({ title: source?.text.trim().split("\n")[0]?.slice(0, 120) ?? "", description: source?.text ?? "", acceptance: [], status: "awaiting_user" });
  const [answer, setAnswer] = useState<TaskListAnswer | null>(null);
  const [chosen, setChosen] = useState<Chosen>(initialTaskId ?? (stage === "edit" ? EDIT_TASK : stage === "result" ? RESULT_TASK : source ? null : undefined));
  const [fields, setFields] = useState<TaskFields>(draft);
  const [saved, setSaved] = useState(() => JSON.stringify(draft()));
  const [tab, setTab] = useState<"content" | "result">(stage === "result" ? "result" : "content");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [uncertain, setUncertain] = useState(() => controller.pending(workspace)?.kind === "uncertain");
  const task = answer?.tasks.find((each) => each.task_id === chosen);
  const dirty = chosen !== undefined && JSON.stringify(fields) !== saved;

  const show = (id: Chosen, tasks: readonly Task[]) => {
    const next = structuredClone(tasks.find((each) => each.task_id === id)?.fields ?? draft());
    setChosen(id); setFields(next); setSaved(JSON.stringify(next));
  };
  const read = async (id: Chosen) => {
    setBusy(true);
    try {
      const next = await controller.read(workspace);
      setAnswer(next); show(id, next.tasks); setError(null);
    } catch (cause) { setError(messageOf(cause)); } finally { setBusy(false); }
  };
  useEffect(() => { void read(chosen); }, [controller, workspace]);

  /** 고치던 내용이 있으면 버리기 전에 묻는다. */
  const mayLeave = async () => !dirty || await askConfirm("저장하지 않은 내용이 있습니다. 버릴까요?", "버리기");
  const choose = async (id: Chosen) => {
    if (id === chosen || !(await mayLeave())) return;
    if (id === null) controller.beginDraft(workspace);
    setError(null); setNotice(null); setTab("content"); show(id, answer?.tasks ?? []);
  };
  const close = async () => { if (await mayLeave()) onClose(); };
  const finish = async (run: () => Promise<TaskSaveOutcome>) => {
    setBusy(true); setError(null); setNotice(null);
    try {
      const outcome = await run();
      setUncertain(outcome.kind === "uncertain");
      if (outcome.kind !== "saved") { setError(outcome.message); return; }
      onSaved(outcome.taskId, Boolean(source && !chosen));
      setNotice("저장했습니다.");
      await read(outcome.taskId);
    } catch (cause) { setError(messageOf(cause)); } finally { setBusy(false); }
  };
  const save = () => finish(() => controller.save(workspace, chosen ?? null, fields, answer?.planning_revision ?? null));
  const recover = () => finish(() => controller.recover(workspace));
  const reload = async () => { if (await mayLeave()) { setNotice(null); await read(chosen); } };
  return { workspace, controller, answer, chosen, task, fields, setFields, tab, setTab, busy, error, notice, uncertain, dirty, choose, close, save, recover, reload };
}
export type Tasks = ReturnType<typeof useTasks>;

const ago = (at: string) => {
  const minutes = Math.max(0, Math.round((Date.now() - Date.parse(at)) / 60_000));
  return minutes < 60 ? `${minutes}분 전` : minutes < 1440 ? `${Math.floor(minutes / 60)}시간 전` : `${Math.floor(minutes / 1440)}일 전`;
};
export const StatusChip = ({ task }: { task: Task }) => <span className="te-status" data-status={statusOf(task)}>{STATUS[statusOf(task)]}</span>;

/** 찾기는 끝난 작업까지 제목과 작업 ID 로 찾는다. 그래서 "작업 ID로 열기" 칸이 따로 없다. */
export function TaskList({ tasks }: { tasks: Tasks }) {
  const { answer, chosen, task } = tasks;
  const [text, setText] = useState("");
  const [closed, setClosed] = useState<boolean | null>(null);
  // 고른 작업이 바뀌면 그 작업이 있는 쪽을 보인다.
  useEffect(() => { if (task) setClosed(null); }, [task?.task_id]);
  const all = [...(answer?.tasks ?? [])].sort((a, b) => ORDER.indexOf(statusOf(a)) - ORDER.indexOf(statusOf(b)) || Date.parse(b.updated_at) - Date.parse(a.updated_at));
  const showClosed = closed ?? (task ? isClosed(task) : false);
  const wanted = text.trim().toLowerCase();
  const rows = wanted ? all.filter((each) => `${each.fields.title} ${each.task_id}`.toLowerCase().includes(wanted)) : all.filter((each) => isClosed(each) === showClosed);
  const count = (done: boolean) => all.filter((each) => isClosed(each) === done).length;
  return <div className="te-list" data-testid="te-list">
    <div className="te-list-top">
      <input type="search" placeholder="제목이나 작업 ID 로 찾기" aria-label="작업 찾기" value={text} onChange={(event) => setText(event.target.value)} data-testid="te-search" />
      <button type="button" className="button" onClick={() => void tasks.choose(null)} data-testid="te-new"><Icon name="plus" size={13} />새 작업</button>
    </div>
    {!wanted && <div className="te-tabs" role="group" aria-label="작업 상태">
      <button type="button" aria-pressed={!showClosed} onClick={() => setClosed(false)}>열린 작업 {count(false)}</button>
      <button type="button" aria-pressed={showClosed} onClick={() => setClosed(true)} data-testid="te-closed">끝난 작업 {count(true)}</button>
    </div>}
    <ul>
      {rows.map((each) => <li key={each.task_id}>
        <button type="button" className="te-row" aria-current={each.task_id === chosen || undefined} onClick={() => void tasks.choose(each.task_id)} data-testid="te-row">
          <span className="te-row-title">{each.fields.title}</span>
          <span className="te-row-meta"><StatusChip task={each} />{ago(each.updated_at)}</span>
        </button>
      </li>)}
      {answer && rows.length === 0 && <li className="muted te-empty">찾는 작업이 없습니다.</li>}
    </ul>
  </div>;
}

function Criteria({ value, onChange }: { value: TaskAcceptanceCriterion[]; onChange(next: TaskAcceptanceCriterion[]): void }) {
  const last = useRef<HTMLDivElement>(null);
  const [added, setAdded] = useState(false);
  useEffect(() => { if (added) { last.current?.querySelector("textarea")?.focus(); setAdded(false); } }, [added]);
  const change = (index: number, patch: Partial<TaskAcceptanceCriterion>) => onChange(value.map((each, at) => (at === index ? { ...each, ...patch } : each)));
  return <div className="te-criteria">
    <h3>완료 기준 <span className="muted">{value.length}</span></h3>
    {value.map((each, index) => <div className="te-criterion" key={each.id} ref={index === value.length - 1 ? last : undefined} data-testid="te-criterion">
      <textarea aria-label={`기준 ${index + 1}`} rows={1} placeholder="무엇이 되면 끝인가?" value={each.scenario} onChange={(event) => change(index, { scenario: event.target.value })} />
      <button type="button" className="icon-button" aria-label={`기준 ${index + 1} 지우기`} title="기준 지우기" onClick={() => onChange(value.filter((_, at) => at !== index))}><Icon name="close" size={13} /></button>
      <div className="te-criterion-how">
        <select aria-label={`기준 ${index + 1} 확인 방법`} value={each.channel} onChange={(event) => change(index, { channel: event.target.value as TaskAcceptanceChannel, verification_recipe: null })}>
          {Object.entries(CHANNEL).map(([id, label]) => <option key={id} value={id}>{label}</option>)}
        </select>
        {each.channel === "command" && <select aria-label={`기준 ${index + 1} Akra 확인`} value={each.verification_recipe ?? ""} onChange={(event) => change(index, { verification_recipe: (event.target.value || null) as TaskAcceptanceCriterion["verification_recipe"] })}>
          {Object.entries(RECIPE).map(([id, label]) => <option key={id} value={id}>{label}</option>)}
        </select>}
        <label><input type="checkbox" checked={each.essential} onChange={(event) => change(index, { essential: event.target.checked })} />필수</label>
      </div>
    </div>)}
    <button type="button" className="button" data-testid="te-add" onClick={() => { onChange([...value, { id: `criterion-${crypto.randomUUID()}`, scenario: "", channel: "command", essential: true }]); setAdded(true); }}><Icon name="plus" size={13} />기준 더하기</button>
  </div>;
}

export function TaskForm({ tasks }: { tasks: Tasks }) {
  const { fields, setFields, task, chosen, uncertain, busy } = tasks;
  const locked = fields.status === "in_progress";
  return <div className="te-form" data-testid="te-form">
    {locked && <p className="te-note" role="status">진행 중인 작업입니다. 실행이 끝난 뒤에 고칠 수 있습니다.</p>}
    <fieldset disabled={locked || uncertain || busy}>
      <label>제목<input className="te-title" value={fields.title} onChange={(event) => setFields({ ...fields, title: event.target.value })} data-testid="te-title" /></label>
      <label>설명<textarea rows={4} value={fields.description ?? ""} onChange={(event) => setFields({ ...fields, description: event.target.value })} /></label>
      <Criteria value={fields.acceptance ?? []} onChange={(acceptance) => setFields({ ...fields, acceptance })} />
    </fieldset>
    {task && <details className="te-more"><summary>자세한 정보</summary><p>작업 ID <code>{task.task_id}</code></p><p>완료 기준의 판 {task.acceptance_revision}</p><p>저장소 {tasks.workspace}</p></details>}
    {chosen === null && <p className="muted">저장하면 "답 필요" 상태가 됩니다. 실행은 따로 정합니다.</p>}
  </div>;
}

/** 저장 막대이다. 저장하지 못하는 이유가 단추 옆에 있다. */
export function SaveBar({ tasks }: { tasks: Tasks }) {
  const { fields, answer, chosen, busy, error, notice, uncertain, dirty } = tasks;
  const invalid = taskCriteriaError(fields);
  const reason = error ?? (dirty && invalid ? invalid : null) ?? notice ?? (dirty ? "저장하지 않은 내용이 있습니다." : "");
  return <footer className="te-bar" data-testid="te-bar">
    <span role="status" className={error ? "error" : "muted"}>{reason}</span>
    <button type="button" className="button" disabled={busy} onClick={() => void tasks.reload()}>{busy ? "읽는 중…" : "새로 고침"}</button>
    {uncertain ? <button type="button" className="button primary" disabled={busy} onClick={() => void tasks.recover()}>저장 결과 확인</button>
      : <button type="button" className="button primary" disabled={busy || !answer || !dirty || !!invalid || fields.status === "in_progress"} onClick={() => void tasks.save()} data-testid="te-save">{chosen === null ? "작업 만들기" : "저장"}</button>}
  </footer>;
}

const SESSION: Record<string, string> = { completed: "끝남", running: "실행 중", failed: "실패" };
const PR: Record<string, string> = { merged: "머지됨", open: "열림", closed: "닫힘" };

/** 먼저 "끝났는가" 를 답한다. 실행 ID 와 SHA 는 펼쳐야 보인다. */
export function TaskResult({ tasks: { controller, workspace, chosen, answer } }: { tasks: Tasks }) {
  const [result, setResult] = useState<TaskResultAnswer | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    setResult(null); setError(null);
    if (chosen) void controller.readResult(workspace, chosen).then((next) => { if (current) setResult(next); }, (cause) => { if (current) setError(messageOf(cause)); });
    return () => { current = false; };
  }, [controller, workspace, chosen, answer?.planning_revision]);
  if (error) return <p className="error te-form">{error}</p>;
  if (!result) return <p className="muted te-form">결과를 읽는 중…</p>;
  const criteria = result.evidence.tasks.find((each) => each.scope.task_id === chosen)?.criteria ?? [];
  const passed = criteria.filter((each) => each.state === "pass").length;
  return <div className="te-form te-result" data-testid="te-result">
    <section>
      <h3>완료 기준 {criteria.length > 0 && <span className="muted">{criteria.length}개 가운데 {passed}개 확인</span>}</h3>
      <ul>{criteria.map((each) => {
        const byAkra = each.host_verification?.state === "passed";
        return <li key={each.criterion.id} data-ok={each.state === "pass"}>
          <Icon name={each.state === "pass" ? "check" : "clock"} size={14} /><span>{each.criterion.scenario}</span>
          <span className="muted">{each.state !== "pass" ? "아직 확인 안 함" : byAkra ? "Akra 가 확인" : "작업자가 보고"}</span>
        </li>;
      })}</ul>
      {criteria.length === 0 && <p className="muted">완료 기준이 없습니다.</p>}
    </section>
    <section>
      <h3>PR</h3>
      {result.pull_requests.map((pr) => <p key={pr.record_id} className="te-pr">
        <Icon name="pullRequest" size={14} /><strong>#{pr.number}</strong><span className="te-status" data-status={pr.state === "merged" ? "done" : "ready"}>{PR[pr.state] ?? pr.state}</span><span className="muted">{pr.reason}</span>
        <button type="button" className="button" onClick={() => window.akra.github.openExternal(pr.url)} data-testid="te-pr-open">GitHub 에서 열기</button>
      </p>)}
      {result.pull_requests.length === 0 && <p className="muted">{result.pr_lineage_complete ? "연결된 PR 이 없습니다." : "일부 PR 의 연결을 확인하지 못했습니다."}</p>}
    </section>
    <section>
      <h3>실행</h3>
      {result.sessions.map((session) => <div key={session.session_key}>
        <p>{SESSION[session.state] ?? session.state} · {ago(session.updated_at)}</p><p className="muted">{session.worker_validation_summary}</p>
      </div>)}
      {result.sessions.length === 0 && <p className="muted">아직 실행하지 않았습니다.</p>}
    </section>
    {(result.sessions.length > 0 || result.pull_requests.length > 0) && <details className="te-more"><summary>자세한 정보</summary>
      {result.sessions.map((session) => <p key={session.session_key}>실행 <code>{session.session_key}</code> · 브랜치 <code>{session.branch}</code></p>)}
      {result.pull_requests.map((pr) => <p key={pr.record_id}>머지 커밋 <code>{pr.merge_sha ?? "없음"}</code> · 기록 <code>{pr.record_id}</code></p>)}
    </details>}
  </div>;
}

export function Empty() {
  return <p className="muted te-none">작업을 고르거나 새 작업을 만드세요.</p>;
}

export function ContentTabs({ tasks: { tab, setTab, chosen } }: { tasks: Tasks }) {
  if (!chosen) return null;
  return <div className="te-tabs" role="tablist">
    <button type="button" role="tab" aria-selected={tab === "content"} onClick={() => setTab("content")}>내용</button>
    <button type="button" role="tab" aria-selected={tab === "result"} onClick={() => setTab("result")} data-testid="te-tab-result">결과</button>
  </div>;
}

export function TaskDialog({ tasks, children }: { tasks: Tasks; children: ReactNode }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => { dialog.current?.showModal(); }, []);
  return <dialog ref={dialog} className="te-dialog" aria-label="작업" data-testid="te" onCancel={(event) => { event.preventDefault(); void tasks.close(); }}>
    <header className="te-head"><h2 title={tasks.workspace}>{tasks.workspace.split("/").at(-1)} 의 작업</h2><button type="button" className="icon-button" aria-label="닫기" onClick={() => void tasks.close()} data-testid="te-close"><Icon name="close" size={15} /></button></header>
    {children}
  </dialog>;
}
