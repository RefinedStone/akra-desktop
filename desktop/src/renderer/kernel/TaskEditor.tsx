import { useEffect, useRef, useState } from "react";
import { t } from "../../shared/i18n";
import { AgentArmedMark } from "../agentUi/AgentArmedMark";
import { AgentFillMark } from "../agentUi/AgentFillMark";
import { useArmedAction } from "../agentUi/invoke";
import { askConfirm } from "../design/askConfirm";
import { Icon } from "../design/icons";
import { T } from "../design/T";
import { noteUnsavedText } from "../session/unsavedEdits";
import { folderName } from "../sidebar/threadStatus";
import { TaskCriteriaEditor } from "./TaskCriteriaEditor";
import { TaskResultView } from "./TaskResultView";
import { taskCriteriaError, type TaskAuthoringController, type TaskListAnswer, type TaskSaveOutcome } from "./taskAuthoring";
import { agoLabel, isClosedTask, startRefusal, startsByHand, TASK_STATUS_LABEL, taskRows, taskStartText, taskStatus, taskStatusChoices, taskStatusNote } from "./taskList";
import type { TaskFields } from "./protocol";
import type { PlanningTaskStatus } from "../../shared/kernel-protocol/generated";
import "./taskEditor.css";

export interface TaskDraftSource {
  text: string;
  threadId: string;
  turnIds: string[];
}

/** `null` 은 새 작업, `undefined` 는 아직 고르지 않은 것이다. */
type ChosenTask = string | null | undefined;

function draftFields(source?: TaskDraftSource): TaskFields {
  return {
    title: source?.text.trim().split("\n")[0]?.slice(0, 120) ?? "",
    description: source?.text ?? "",
    acceptance: [],
    status: "awaiting_user",
  };
}

export function TaskEditor({ workspace, source, initialTaskId, controller, onClose, onSaved, onStart }: {
  workspace: string;
  source?: TaskDraftSource;
  initialTaskId?: string;
  controller: TaskAuthoringController;
  onClose(): void;
  onSaved(taskId: string, createdFromSource: boolean): void;
  /** 글을 새 대화의 입력창에 넣는다. 보내지 않는다. */
  onStart(text: string): void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const alive = useRef(true);
  const saving = useRef(false);
  const creatingFromSource = useRef(false);
  const [snapshot, setSnapshot] = useState<TaskListAnswer | null>(null);
  const [chosen, setChosen] = useState<ChosenTask>(initialTaskId ?? (source ? null : undefined));
  const [fields, setFields] = useState<TaskFields>(() => draftFields(source));
  const [saved, setSaved] = useState(() => JSON.stringify(draftFields(source)));
  const [tab, setTab] = useState<"content" | "result">("content");
  const [busy, setBusy] = useState(false);
  const [reading, setReading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [uncertain, setUncertain] = useState(() => controller.pending(workspace)?.kind === "uncertain");
  const selected = snapshot?.tasks.find((task) => task.task_id === chosen);
  const savedStatus = selected ? taskStatus(selected) : null;
  const status = fields.status ?? "awaiting_user";
  const locked = savedStatus === "in_progress";
  const blocked = busy || reading || uncertain;
  const disabled = blocked || locked || (!!chosen && !selected);
  const dirty = JSON.stringify(fields) !== saved;
  const losesText = dirty && !busy && !uncertain;
  const validation = taskCriteriaError(fields);
  const canSave = !disabled && chosen !== undefined && !!snapshot && !validation && (!chosen || dirty);
  const showsResult = !!chosen && tab === "result";
  // 모델이 준비한 버튼은 강조한다. 사람이 값을 보고 누른다 (plan 36 §5.5).
  const saveArmed = useArmedAction("task-editor/save");

  useEffect(() => {
    alive.current = true;
    dialog.current?.showModal();
    void readTask(chosen);
    return () => { alive.current = false; };
  }, [controller, workspace, initialTaskId]);

  useEffect(() => {
    noteUnsavedText("task", losesText);
    return () => noteUnsavedText("task", false);
  }, [losesText]);

  function show(id: ChosenTask, next: TaskFields): void {
    setChosen(id);
    setFields(next);
    setSaved(JSON.stringify(next));
  }

  async function readTask(id: ChosenTask): Promise<void> {
    setReading(true);
    try {
      const answer = await controller.read(workspace);
      if (!alive.current) return;
      // 편집 대상 ID는 조회가 성공한 뒤에만 snapshot revision·필드와 함께 바꾼다.
      setSnapshot(answer);
      if (id) {
        const task = answer.tasks.find((candidate) => candidate.task_id === id);
        show(id, task ? structuredClone(task.fields) : draftFields());
        if (!task) throw new Error(t("kernel.taskGone", { id }));
      }
      setError(null);
    } catch (failure) {
      if (alive.current) setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      if (alive.current) setReading(false);
    }
  }

  /** 고치던 내용을 버리기 전에 묻는다. 이미 보낸 저장 요청은 창을 닫아도 남으므로 묻지 않는다. */
  const mayDiscard = async (): Promise<boolean> =>
    !losesText || await askConfirm(t("kernel.askDiscard"), t("kernel.discard"));

  async function choose(id: string | null): Promise<void> {
    if (id === chosen || !(await mayDiscard())) return;
    if (id === null) {
      controller.beginDraft(workspace);
      setTab("content");
    }
    const task = snapshot?.tasks.find((candidate) => candidate.task_id === id);
    show(id, task ? structuredClone(task.fields) : draftFields(source));
    setError(null);
    setNotice(null);
  }

  /** 관련 작업은 목록에 없는 새 작업일 수 있다. 그래서 다시 읽고 연다. */
  async function openRelated(id: string): Promise<void> {
    if (!(await mayDiscard())) return;
    setNotice(null);
    await readTask(id);
  }

  /** 새 작업의 글은 저장된 적이 없으므로 그대로 두고 목록만 다시 읽는다. */
  async function refresh(): Promise<void> {
    if (chosen && !(await mayDiscard())) return;
    controller.beginDraft(workspace);
    setNotice(null);
    await readTask(chosen);
  }

  async function showOutcome(outcome: TaskSaveOutcome): Promise<void> {
    if (!alive.current) return;
    setUncertain(outcome.kind === "uncertain");
    if (outcome.kind === "saved") {
      setChosen(outcome.taskId);
      setSaved(JSON.stringify(fields));
      setNotice(t("kernel.saved"));
      setError(null);
      onSaved(outcome.taskId, creatingFromSource.current);
      creatingFromSource.current = false;
      await readTask(outcome.taskId);
    } else {
      setError(outcome.message);
    }
  }

  async function save(recover = false): Promise<void> {
    if (saving.current) return;
    saving.current = true;
    setBusy(true);
    setNotice(null);
    setError(null);
    if (!recover) creatingFromSource.current = Boolean(source && !chosen);
    try {
      const outcome = recover ? await controller.recover(workspace)
        : await controller.save(workspace, chosen ?? null, fields, snapshot?.planning_revision ?? null);
      await showOutcome(outcome);
    } catch (failure) {
      if (alive.current) {
        setUncertain(controller.pending(workspace)?.kind === "uncertain");
        setError(failure instanceof Error ? failure.message : String(failure));
      }
    } finally {
      saving.current = false;
      if (alive.current) setBusy(false);
    }
  }

  /** 목록을 읽은 뒤에 작업자가 가져갔을 수 있다. 누른 때의 작업과 실행 기록을 다시 읽고 넘긴다. */
  async function start(taskId: string): Promise<void> {
    setBusy(true);
    setNotice(null);
    setError(null);
    try {
      const result = await controller.readResult(workspace, taskId);
      if (!alive.current) return;
      const refusal = startRefusal(result);
      if (refusal || !result.task) setError(refusal);
      else onStart(taskStartText(result.task.fields));
    } catch (failure) {
      if (alive.current) setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      if (alive.current) setBusy(false);
    }
  }

  const close = async () => { if (await mayDiscard()) dialog.current?.close(); };
  const progress = uncertain ? t("kernel.saveUnsettled")
    : dirty ? validation ?? t("kernel.unsaved") : notice;

  return (
    <dialog ref={dialog} className="task-editor-dialog" aria-labelledby="task-editor-title" data-testid="task-editor"
      data-agent-surface="task-editor" data-agent-target={chosen === undefined ? "none" : chosen ?? "draft"}
      onClose={onClose} onCancel={(event) => { event.preventDefault(); void close(); }}
      // Chromium 은 두 번째 Escape 부터 cancel 을 막지 못하게 한다. 키에서 막아야 확인 없이 닫히지 않는다.
      onKeyDown={(event) => {
        if (event.key !== "Escape" || event.nativeEvent.isComposing) return;
        event.preventDefault();
        void close();
      }}>
      <header className="task-editor-header">
        <h2 id="task-editor-title" title={workspace}>{t("kernel.tasksOf", { folder: folderName(workspace) })}</h2>
        <button type="button" className="icon-button" onClick={() => void close()} aria-label={t("kernel.closeEditor")}><Icon name="close" size={15} /></button>
      </header>
      <div className="task-editor-split">
        <TaskListPane tasks={snapshot?.tasks} chosen={chosen} blocked={blocked} reading={reading} dirty={dirty} onChoose={(id) => void choose(id)} />
        <div className="task-editor-detail">
          {chosen && <div className="task-editor-tabs" role="tablist" aria-label={t("kernel.taskViews")}>
            <button type="button" role="tab" aria-selected={!showsResult} onClick={() => setTab("content")}>{t("kernel.content")}</button>
            <button type="button" role="tab" aria-selected={showsResult} onClick={() => setTab("result")} data-testid="task-editor-tab-result">{t("kernel.result")}</button>
          </div>}
          <div className="task-editor-scroll">
            {chosen === undefined ? <p className="muted task-editor-none">{t("kernel.chooseTask")}</p>
              : showsResult ? <TaskResultView workspace={workspace} taskId={chosen} revision={snapshot?.planning_revision} controller={controller}
                onOpenTask={blocked ? undefined : (id) => void openRelated(id)} />
                : <form className="task-editor-form" onSubmit={(event) => { event.preventDefault(); if (canSave) void save(); }}>
                  {source && !chosen && <details className="task-editor-source">
                    <summary>{t("kernel.sourceShown")}</summary>
                    <p className="muted">{t("kernel.sourceAt", { thread: source.threadId, turns: source.turnIds.join(", ") })}</p>
                    <blockquote>{source.text}</blockquote>
                  </details>}
                  {locked && <p className="task-editor-note" role="status">{t("kernel.taskLocked")}</p>}
                  <fieldset disabled={disabled} className="task-editor-fields">
                    <label htmlFor="task-editor-state">{t("common.status")}</label>
                    <select id="task-editor-state" value={status} aria-describedby="task-editor-state-note" disabled={taskStatusChoices(savedStatus).length === 1}
                      onChange={(event) => setFields({ ...fields, status: event.target.value as PlanningTaskStatus })}>
                      {taskStatusChoices(savedStatus).map((choice) => <option key={choice} value={choice}>{TASK_STATUS_LABEL[choice]}</option>)}
                    </select>
                    <p id="task-editor-state-note" className="muted" data-testid="task-editor-state-note">{taskStatusNote(status, savedStatus)}</p>
                    <label htmlFor="task-editor-task-title">{t("kernel.taskTitle")}</label>
                    <input id="task-editor-task-title" value={fields.title} required data-agent-field="title"
                      onChange={(event) => setFields({ ...fields, title: event.target.value })} />
                    <AgentFillMark name="task-editor/title" />
                    <label htmlFor="task-editor-description">{t("kernel.taskDescription")}</label>
                    <textarea id="task-editor-description" value={fields.description ?? ""} rows={4} data-agent-field="detail"
                      onChange={(event) => setFields({ ...fields, description: event.target.value })} />
                    <AgentFillMark name="task-editor/detail" />
                    <TaskCriteriaEditor value={fields.acceptance ?? []} onChange={(acceptance) => setFields({ ...fields, acceptance })} disabled={disabled}
                      agentSurface="task-editor" />
                  </fieldset>
                  {chosen ? <details className="task-editor-more" data-testid="task-editor-identity">
                    <summary>{t("kernel.moreDetails")}</summary>
                    <p><T k="kernel.taskIdIs" values={{ id: <code>{chosen}</code> }} /></p>
                    <p>{t("kernel.criteriaVersion", { version: selected?.acceptance_revision ?? t("kernel.notConfirmed") })}</p>
                    <p>{t("kernel.repositoryIs", { path: workspace })}</p>
                  </details> : null}
                </form>}
          </div>
          {(!showsResult || error || progress) && <footer className="task-editor-actions">
            <div className="task-editor-status">
              {error && <p role="alert" className="error" data-testid="task-editor-error">{error}</p>}
              <p role="status" className="muted" data-testid="task-editor-notice">{progress}</p>
              <AgentArmedMark name="task-editor/save" />
            </div>
            {!showsResult && <button type="button" className="button" disabled={busy || reading} onClick={() => void refresh()}>{reading ? t("common.loading") : t("common.refresh")}</button>}
            {!showsResult && selected && startsByHand(taskStatus(selected)) && <button type="button" className="button" disabled={blocked || dirty}
              title={t("kernel.startHint")} onClick={() => void start(selected.task_id)} data-testid="task-editor-start">{t("kernel.startInChat")}</button>}
            {uncertain ? <button type="button" className="button primary" disabled={busy || reading} onClick={() => void save(true)}
              data-testid="task-editor-recover">{t("kernel.checkSave")}</button>
              : chosen !== undefined && <button type="button" className={saveArmed ? "button primary agent-armed" : "button primary"} disabled={!canSave} onClick={() => void save()}
                data-testid="task-editor-save" data-agent-action="save" data-agent-class="commit">{busy ? t("kernel.savingTask") : chosen ? t("kernel.save") : t("kernel.createTask")}</button>}
          </footer>}
        </div>
      </div>
    </dialog>
  );
}

function TaskListPane({ tasks, chosen, blocked, reading, dirty, onChoose }: {
  tasks: TaskListAnswer["tasks"] | undefined;
  chosen: ChosenTask;
  blocked: boolean;
  reading: boolean;
  dirty: boolean;
  onChoose(id: string | null): void;
}) {
  const [search, setSearch] = useState("");
  const [closedPicked, setClosedPicked] = useState<boolean | null>(null);
  const openArmed = useArmedAction("task-editor/open-existing");
  const newArmed = useArmedAction("task-editor/new-task");
  const current = tasks?.find((task) => task.task_id === chosen);
  // 고른 작업이 바뀌면 그 작업이 있는 쪽을 보인다.
  useEffect(() => { if (current) setClosedPicked(null); }, [current?.task_id]);
  const closed = closedPicked ?? (current ? isClosedTask(current) : false);
  const closedCount = tasks?.filter(isClosedTask).length ?? 0;
  const rows = taskRows(tasks ?? [], search, closed);
  return (
    <div className="task-editor-list">
      <div className="task-editor-list-top">
        <input type="search" placeholder={t("kernel.findPlaceholder")} aria-label={t("kernel.findTasks")} value={search} data-testid="task-editor-search"
          onChange={(event) => setSearch(event.target.value)} onKeyDown={(event) => {
            if (event.key !== "Escape" || !search || event.nativeEvent.isComposing) return;
            event.preventDefault();
            event.stopPropagation();
            setSearch("");
          }} />
        {/* 고치던 내용이 있으면 버리는 버튼이다. 그때는 모델이 누르지 못하고 준비만 한다. */}
        <button type="button" className={newArmed ? "button agent-armed" : "button"} disabled={blocked} onClick={() => onChoose(null)} data-testid="task-editor-new"
          data-agent-action="new-task" data-agent-class={dirty ? "commit" : "local"}><Icon name="plus" size={13} />{t("kernel.newTask")}</button>
      </div>
      <AgentArmedMark name="task-editor/new-task" />
      {!search.trim() && <div className="task-editor-tabs" role="group" aria-label={t("kernel.taskStatus")}>
        <button type="button" aria-pressed={!closed} onClick={() => setClosedPicked(false)}>{t("kernel.openTasks", { count: (tasks?.length ?? 0) - closedCount })}</button>
        <button type="button" aria-pressed={closed} onClick={() => setClosedPicked(true)} data-testid="task-editor-closed">{t("kernel.closedTasks", { count: closedCount })}</button>
      </div>}
      <AgentArmedMark name="task-editor/open-existing" />
      <fieldset disabled={blocked} className={openArmed ? "agent-armed" : undefined} aria-label={t("kernel.openExisting")} data-testid="task-editor-list"
        data-agent-action="open-existing" data-agent-class="commit">
        <ul>
          {rows.map((task) => <li key={task.task_id}>
            <button type="button" className="task-editor-row" aria-current={task.task_id === chosen || undefined} title={task.fields.title}
              onClick={() => onChoose(task.task_id)} data-testid="task-editor-row" data-task-id={task.task_id}>
              <span className="task-editor-row-title">{task.fields.title}</span>
              <span className="task-editor-row-meta"><span className="task-status" data-status={taskStatus(task)}>{TASK_STATUS_LABEL[taskStatus(task)]}</span>{agoLabel(task.updated_at)}</span>
            </button>
          </li>)}
        </ul>
        {tasks ? rows.length === 0 && <p className="muted">{search.trim() ? t("kernel.noMatch") : closed ? t("kernel.noClosedTasks") : t("kernel.noOpenTasks")}</p>
          : <p className="muted">{reading ? t("common.loading") : t("kernel.tasksUnreadable")}</p>}
      </fieldset>
    </div>
  );
}
