import { useHiddenChecks } from "./useHiddenChecks";
import { WatchSheet, useWatches } from "./WatchSheet";
import { StageSettings } from "./StageSettings";
import type { EngineSettingsController } from "../views/engineSettings";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type FormEvent, type ReactNode } from "react";

import type { Question, ReadResult, Said, WorkView } from "../../shared/akraWork";
import { t } from "../../shared/i18n";
import { botCodexNote } from "../session/codexVersion";
import { isNewLineKey, isSendKey } from "../conversation/composerKeys";
import { useCompositionCommit } from "../conversation/useCompositionCommit";
import { useSettings } from "../session/settingsStore";
import { MOD_KEY } from "../session/modifierKey";
import { activeWork, answerQuestion, inTalkOrder, restoreDraft, sendDraft, setDraft, foldKey, setPartOpen, shownEdits, useAkraSurface, type AkraSurfaceSource } from "./akraSurface";
import { Candidates, ContextList, ContextMap, ReadContext, type OpenSource } from "./AkraContext";
import { hidesText, type KnownContext, projectOf, saidNumber, talkedProjects, talkPlace, workProjectName } from "./contextView";
import { displayProjects, label, owner, projectContext } from "./manyProjects";
import { ProjectTabs } from "./ProjectTabs";
import { shortLabel, technicalQuestion, technicalStatus, visibleWork } from "./focusModel";
import { Correction, DecisionLinks, DecisionRows, projectQuestions, type Decision } from "./ProjectQuestions";
import { parallelNotice, parallelTrouble } from "../kernel/parallelNotice";
import type { KernelView } from "../kernel/kernelConnection";
import { SheetBody } from "./SheetBody";
import "./akra.css";

const MAX_INPUT_HEIGHT_PX = 220;
const STAGE_LABEL = { deciding: "akra.stage.deciding", doing: "akra.stage.doing", checking: "akra.stage.checking", done: "akra.stage.done", stopped: "akra.stage.stopped" } as const;

interface ParallelRun {
  kernel: KernelView;
  refresh(): Promise<void>;
  start(workspace: string): Promise<void>;
}

function waitingForParallel(view: WorkView, workspace: string | null, run?: ParallelRun) {
  const kernel = run?.kernel;
  if (!workspace || !kernel || kernel.phase !== "attached" || kernel.workspace !== workspace ||
      kernel.parallel?.enabled !== false) return false;
  return hasHandedBuild(view, workspace);
}

export function hasHandedBuild({ work, bots, notStarted }: WorkView, workspace: string) {
  if (work.stage !== "doing" || notStarted) return false;
  const folder = /^[A-Za-z]:[\\/]/.test(workspace) ? workspace.replaceAll("\\", "/") : workspace;
  if (work.repository?.workspace !== folder && work.repository?.workspace !== workspace) return false;
  return bots?.some(bot => bot.engine === "codex" && bot.role === "build" && bot.state === "thrown" &&
    work.chunks.some(chunk => chunk.id === bot.chunkId && chunk.attemptId === bot.attemptId &&
      chunk.state === "building" && !chunk.pull)) ?? false;
}

function stageLabel(view: WorkView, waiting = false): string {
  if (waiting) return t("akra.stage.parallelWait");
  return t(view.notStarted ? "akra.stage.notStarted" : STAGE_LABEL[view.work.stage]);
}

function StopWork({ view, source }: { view: WorkView; source: AkraSurfaceSource }) {
  const [state, setState] = useState<"idle" | "confirm" | "pending" | "failed">("idle");
  const { work } = view;
  if (work.stage === "stopped" || work.stage === "done") return null;
  const stop = async () => {
    setState("pending");
    try {
      await source.stop({ workId: work.id, revision: work.revision });
      setState("idle");
    } catch { setState("failed"); }
  };
  return state === "idle" ?
    <button type="button" className="akra-link" data-testid="akra-stop" onClick={() => setState("confirm")}>{t("akra.stop")}</button> :
    <div className="akra-choice">
      <p>{t("akra.stopHint")}</p>
      {state === "failed" && <p role="alert">{t("akra.stopFailed")}</p>}
      <div className="akra-options">
        <button type="button" disabled={state === "pending"} onClick={() => setState("idle")} data-testid="akra-stop-cancel">{t("akra.stopCancel")}</button>
        <button type="button" disabled={state === "pending"} onClick={() => void stop()} data-testid="akra-stop-confirm">
          {t(state === "pending" ? "akra.stopping" : "akra.stopConfirm")}
        </button>
      </div>
    </div>;
}

function Sheet({ view, source, context, name, children, parallel }: { parallel?: ParallelRun; view: WorkView; source: AkraSurfaceSource; context: KnownContext; name?: string; children?: ReactNode }) {
  const [refreshing, setRefreshing] = useState(false);
  const control = parallel?.kernel.parallelControl;
  const state = parallel?.kernel.parallel;
  const notice = state?.supervisor?.notice ? parallelNotice(state.supervisor.notice) : null;
  const detail = notice ? notice.detail : parallelTrouble(state?.status);
  const folds = useAkraSurface((state) => state.folds);
  const [opening, setOpening] = useState(false);
  const [failed, setFailed] = useState(false);
  const { work, dotRoom } = view;
  const openRoom = async () => {
    if (!dotRoom || opening) return;
    setOpening(true); setFailed(false);
    try { await source.openRoom(dotRoom); } catch { setFailed(true); }
    finally { setOpening(false); }
  };
  return <section className="akra-column akra-sheet" data-testid="akra-sheet" aria-label={t("akra.sheet")}>
    <div className="akra-scroll">
      <div className="akra-line"><h2 className="akra-goal akra-grow">{name !== undefined ? shortLabel(work.goal, 64) : work.goal}</h2>
        {dotRoom && <button type="button" className="akra-link" disabled={opening} onClick={() => void openRoom()} data-testid="akra-open-room">{t("akra.openRoom")}</button>}
      </div>
      <p className="akra-dim">{name ?? workProjectName(context, work)}</p>
      {name !== undefined && shortLabel(work.goal, 64) !== work.goal && <details className="akra-focus-goal"><summary>{t("akra.focus.fullGoal")}</summary><p className="akra-text">{work.goal}</p></details>}
      {name !== undefined && work.stage !== "done" && work.stage !== "stopped" && work.budget.sendsLeft === 0 &&
        <p className="akra-dim" data-testid="akra-focus-budget">{t("akra.focus.budget")}</p>}
      <div className="akra-line">
        <p className="akra-state akra-grow" data-testid="akra-stage" role="status">{stageLabel(view, !!parallel)}</p>
        <StopWork key={JSON.stringify([work.id, work.revision])} view={view} source={source} />
      </div>
      {parallel && control && <div data-testid="akra-parallel-wait">
        {!control.uncertain && !control.pending && <p>{t("akra.parallelScope")}</p>}
        {!control.uncertain && (notice || detail) && <p role="status">{notice?.text ?? t("kernel.parallelBlocked")}</p>}
        {!control.uncertain && detail && <details><summary>{t("kernel.kernelReason")}</summary><p>{detail}</p></details>}
        {control.error && <p role="alert">{control.error}</p>}
        {control.uncertain && <p role="status">{t("kernel.refreshToRead", { notice: control.notice ?? "" })}</p>}
        {control.uncertain ? <button type="button" disabled={refreshing || control.pending !== null} onClick={() => {
          setRefreshing(true);
          void parallel.refresh().finally(() => setRefreshing(false));
        }}>{refreshing ? t("common.loading") : t("common.refresh")}</button>
          : !notice?.outsideRepository && <button type="button" disabled={control.pending !== null}
          onClick={() => void parallel.start(parallel.kernel.workspace!)}>
          {control.pending ? t("kernel.startRequested") : t("akra.startParallel")}
        </button>}
      </div>}
      {name !== undefined && work.stage === "stopped" && <p className="akra-dim">{t("akra.many.stopped")}</p>}
      {failed && <p role="alert">{t("akra.roomFailed")}</p>}
      {work.sheet.map((part) => {
        const open = folds[foldKey(work.id, part.id)] ?? !part.folded;
        const hidden = hidesText(context, view, part.id);
        return <section className="akra-part" key={part.id} data-testid={`akra-part-${part.id}`}>
          <h3><button type="button" className="akra-part-toggle" aria-expanded={open} onClick={() => setPartOpen(work.id, part.id, !open)}
            aria-controls={`akra-part-${encodeURIComponent(work.id)}-${encodeURIComponent(part.id)}`}>
            <span aria-hidden="true">{open ? "▾" : "▸"}</span> {(!hidden || part.body.kind === "facts") && part.title || t("akra.details")}
          </button></h3>
          <div hidden={!open} id={`akra-part-${encodeURIComponent(work.id)}-${encodeURIComponent(part.id)}`}><SheetBody body={part.body} view={view} context={context} hidden={hidden} /></div>
        </section>;
      })}
      {children}
    </div>
  </section>;
}

/** The one line under the input: whether Akra replies, is listening now, needs a newer Codex, or could not reply. */
function Note({ snapshot, source }: { snapshot: ReadResult; source: AkraSurfaceSource }) {
  const text = !snapshot.answering ? "akra.notAnswering"
    : snapshot.listening === "now" ? "akra.listening"
    : snapshot.oldCodex || snapshot.listening === "failed" ? "akra.listenFailed" : "akra.keepTalking";
  const failed = text === "akra.listenFailed";
  return <div className="akra-line">
    <p className="akra-dim" role="status" data-testid="akra-note">{failed && snapshot.oldCodex ? botCodexNote(snapshot.oldCodex) : t(text)}</p>
    {failed && <button type="button" className="akra-link" data-testid="akra-listen"
      onClick={() => void source.listen().catch(() => undefined)}>{t("common.retry")}</button>}
  </div>;
}

function Choice({ workId, question, hidden, source }: { workId: string; question: Question; hidden: boolean; source: AkraSurfaceSource }) {
  const key = JSON.stringify([workId, question.id]);
  const status = useAkraSurface((state) => state.answers[key]);
  const offer = useAkraSurface(state => status === "unknown" ? state.resends[key] : undefined);
  const [selection, setSelection] = useState<{ id: string; optionId: string; label: string }>();
  const selected = offer?.optionId ?? (selection && selection.id === offer?.id
    ? question.options.find(option => option.id === selection.optionId && option.label === selection.label)?.id : undefined);
  const pending = status === "pending" || status === "sent" || status === "unknown";
  const failed = status === "unknown" || status === "rejected";
  const pick = (optionId: string, resendId?: string) => answerQuestion(source, key, { workId, questionId: question.id, optionId }, resendId);
  if (hidden) return <div className="akra-choice" data-testid="akra-choice"><p className="akra-dim">{t("akra.questionHidden")}</p></div>;
  return <div className="akra-choice" data-testid="akra-choice">
    <p>{question.text}</p><div className="akra-options">{question.options.map((option) =>
      <button key={option.id} type="button" disabled={pending && (!offer || !!offer.optionId)} aria-pressed={offer && option.id === selected}
        onClick={() => offer ? setSelection({ id: offer.id, optionId: option.id, label: option.label }) : void pick(option.id)}
        data-testid={`akra-pick-${option.id}`}>{option.label}</button>)}</div>
    {offer ? <div className="akra-line">
      <p role="alert">{t("akra.notDelivered")} {!selected && t("akra.reselect")}</p>
      <button type="button" className="primary" disabled={!selected} onClick={() => selected && void pick(selected, offer.id)}>
        {t("akra.resend")}
      </button>
    </div> : failed && <p role="alert">{t(status === "unknown" ? "akra.answerUnknown" : "akra.answerRejected")}</p>}
  </div>;
}

/** 말 하나이다. 맥락이 켜져 있을 때만 읽은 맥락과 고를 프로젝트가 붙는다. */
function Line({ line, said, context, source, open, many }: { many: boolean; line: Said; said: readonly Said[]; context: KnownContext; source: AkraSurfaceSource; open: OpenSource }) {
  // 대화와 목록은 따로 도착한다. 예전 Gateway가 본문에 인용을 남겨도 확인한 뒤에만 보인다.
  const hide = !many && line.who === "akra" && line.readPieces?.some(piece => projectOf(context, piece.projectId)?.locked !== false);
  const text = <p className={line.who === "me" ? "akra-me" : "akra-reply"} data-said={line.number}>{hide ? t("akra.pastHidden") : line.text}</p>;
  if (!context) return text;
  return <>
    {line.projectCandidates?.length ? <Candidates ask={line} said={said} context={context} source={source}>{text}</Candidates> : text}
    {!!line.readPieces?.length && <ReadContext pieces={line.readPieces} context={context} open={open} />}
  </>;
}

const noContext = () => null;
const noChanges = () => () => undefined;

export function AkraWorkspace({ source, engineSettings, workspace, picker, parallel }: {
  engineSettings?: EngineSettingsController;
  parallel?: ParallelRun;
  source: AkraSurfaceSource;
  /** 한 저장소만 쓰는 화면에서 고른 폴더다. 여러 프로젝트의 말은 폴더 없이 보낸다. */
  workspace: string | null;
  /** `workspace` 를 고르는 곳이다. */
  picker?: ReactNode;
}) {
  const read = useSyncExternalStore(source.subscribe, source.getSnapshot, source.getSnapshot);
  const snapshot = useMemo(() => displayProjects(read), [read]);
  const many = snapshot.projects !== undefined;
  const target = many ? null : workspace;
  const watches = useWatches(source, snapshot, workspace);
  const openWatch = (id: string) => { watches.select(id); setPanelOverride(true); setStructure(false); };
  const [selected, setSelected] = useState("");
  const latest = activeWork(snapshot);
  const chosen = snapshot.works.find(view => view.work.id === selected);
  const work = chosen ?? latest;
  const choices = snapshot.works.filter(view => view === chosen || (view.work.stage !== "done" && view.work.stage !== "stopped"));
  const sheet = work;
  const draft = useAkraSurface((state) => state.draft);
  const savedDraft = useAkraSurface(state => state.savedDraft);
  const sending = useAkraSurface((state) => state.sending);
  const failed = useAkraSurface((state) => state.sendFailed);
  const offer = useAkraSurface(state => failed === "unknown" ? state.resends.say : undefined);
  const known = useSyncExternalStore(source.context?.subscribe ?? noChanges, source.context?.getSnapshot ?? noContext, source.context?.getSnapshot ?? noContext);
  const context = useMemo<KnownContext>(() => {
    if (snapshot.projects) return projectContext(known, snapshot.projects);
    // 잠금 알림 뒤에는 목록을 확인할 때까지 맥락과 구조 보기에 앞의 이름이나 글을 남기지 않는다.
    return known?.stale ? { stale: true, projects: [], pieces: [] } : known;
  }, [known, snapshot.projects]);
  // 답이 새 맥락을 남기므로, 화면을 열 때와 맥락이 있는 말이 올 때 목록을 다시 읽는다.
  const contextLine = snapshot.said.findLast((line) => line.readPieces?.length || line.projectCandidates?.length || line.projectId)?.number;
  // 처음 보는 폴더의 일이면 그 폴더가 새 저장소인지 다시 묻는다.
  const folders = [...new Set(snapshot.works.map(({ work }) => work.repository?.workspace))].join("\n");
  // Gateway 는 바뀐 것을 아직 알리지 않는다. 다른 창에서 고치거나 잠그고 돌아올 때도 다시 읽는다.
  useEffect(() => {
    const read = () => void source.context?.refresh();
    read();
    window.addEventListener("focus", read);
    return () => window.removeEventListener("focus", read);
  }, [source.context, contextLine, folders]);
  const [structure, setStructure] = useState(false);
  const surface = useRef<HTMLElement>(null);
  const [narrow, setNarrow] = useState(false);
  const [panelOverride, setPanelOverride] = useState<boolean | null>(null);
  const panelOpen = panelOverride ?? !narrow;
  useLayoutEffect(() => {
    const node = surface.current;
    if (!node || !many) return;
    const measure = () => setNarrow(node.clientWidth <= 740);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  }, [many]);
  const map = structure && !!context;
  // 고치는 중이면 그 프로젝트에 머문다. 새 답이 와도 쓰던 글이 화면에서 사라지지 않는다.
  const edits = useAkraSurface((state) => state.edits);
  const editing = shownEdits(edits, context).find(({ piece }) => !many || projectOf(context, piece.projectId))?.piece.projectId;
  const contextProject = many ? undefined : editing ?? talkedProjects(snapshot.said).find((id) => projectOf(context, id));
  const talk = useRef<HTMLDivElement>(null);
  const following = useRef(true);
  const input = useRef<HTMLTextAreaElement>(null);
  const ime = useCompositionCommit();
  const sendKey = useSettings((state) => state.sendKey);
  const sendShortcut = sendKey === "enter" ? "Enter" : MOD_KEY === "⌘" ? "⌘+Enter" : "Ctrl+Enter";
  // Composer처럼 내용에 맞추되, 긴 글은 입력창 안에서 스크롤한다.
  const fit = useCallback(() => {
    const node = input.current;
    if (!node) return;
    node.style.height = "auto";
    const border = node.offsetHeight - node.clientHeight;
    node.style.height = `${Math.min(node.scrollHeight + border, MAX_INPUT_HEIGHT_PX)}px`;
    if (following.current) talk.current?.scrollTo({ top: talk.current.scrollHeight });
  }, []);
  useLayoutEffect(fit, [draft, fit]);
  useEffect(() => {
    const node = input.current;
    if (!node) return;
    // 높이 변경은 다시 재지 않는다. 창·패널 폭이 바뀔 때만 다음 프레임에서 맞춘다.
    let width = -1;
    let frame = 0;
    const observer = new ResizeObserver(([entry]) => {
      if (!entry || entry.contentRect.width === width) return;
      width = entry.contentRect.width;
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(fit);
    });
    observer.observe(node);
    return () => { observer.disconnect(); cancelAnimationFrame(frame); };
  }, [fit]);
  const dismissed = useHiddenChecks();
  const technical: Decision[] = [];
  const decisions: Decision[] = many ? snapshot.works.flatMap(view => view.work.questions.flatMap(question => {
    const project = owner(snapshot.projects!, view.work);
    const hidden = !visibleWork(view, project) || (!!question.decisionId && hidesText(context, view, question.decisionId));
    const heading = label(project);
    const item = {
      id: JSON.stringify([view.work.id, question.id]),
      caption: heading + " · " + (hidden ? t("akra.askHidden") : shortLabel(view.work.goal, 24)),
      heading,
      body: <Choice workId={view.work.id} question={question} source={source} hidden={hidden} />,
    };
    if (technicalQuestion(view, question)) {
      const status = t(hidden ? "akra.askHidden" : technicalStatus(view));
      const id = JSON.stringify([view.work.projectId?.id, view.work.projectId?.generation, view.work.revision, item.id]);
      technical.push({ ...item, id, heading: heading + " · " + status, status,
        body: <>{item.body}<button type="button" className="akra-link" data-testid="akra-hide-check"
          onClick={() => dismissed.change([id], true)}>{t("akra.focus.hideCheck")}</button></> });
      return [];
    }
    return [item];
  })) : [];
  if (many) decisions.push(...projectQuestions(snapshot.parts, source));
  // Repeated snapshots/IDs must not multiply controls. Distinct questions retain their own answer identity.
  const unique = (items: Decision[]) => [...new Map(items.map(item => [item.id, item])).values()];
  const humanDecisions = unique(decisions);
  const checks = unique(technical);
  const technicalDecisions = checks.filter(item => !dismissed.ids.has(item.id));
  const hiddenChecks = checks.filter(item => dismissed.ids.has(item.id));
  const questions = many ? humanDecisions.length + technicalDecisions.length : work?.work.questions;
  useEffect(() => {
    if (following.current && !(many && (draft || ime.composing.current || talk.current?.contains(document.activeElement)))) {
      talk.current?.scrollTo({ top: talk.current.scrollHeight });
    }
  }, [snapshot.said, questions, context, many]);
  const openSource: OpenSource = async ({ sourceKind, sourceRef }) => {
    if (sourceKind === "talk") {
      const place = talkPlace(sourceRef);
      return place !== null && source.context !== undefined && source.context.openTalk(place);
    }
    const line = talk.current?.querySelector<HTMLElement>(`[data-said="${saidNumber(sourceRef)}"]`);
    if (!line) return false;
    line.tabIndex = -1;
    line.focus({ preventScroll: true });
    line.scrollIntoView({ block: "center" });
    return true;
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    void sendDraft(source, target);
  };
  const pieces = contextProject !== undefined && source.context && <ContextList projectId={contextProject} context={context} source={source.context} open={openSource} />;
  const hasPanel = many ? !!snapshot.projects?.length || snapshot.works.some(v => !v.work.projectId) : sheet || pieces;
  return <section className={map && !many ? "akra-workspace akra-map" : hasPanel ? "akra-workspace" : "akra-workspace akra-alone"}
    ref={surface} data-narrow={narrow || undefined} data-many={many || undefined} data-panel-collapsed={many && hasPanel && !panelOpen || undefined} data-testid="akra-workspace">
    <section className="akra-column akra-talk" aria-label={t("akra.conversation")}>
      <div className="akra-head"><h2>{t("akra.name")}</h2>
        {many ? <span className="akra-grow" /> : <div className="home-pickers" data-testid="akra-project">{picker}</div>}
        {many && hasPanel && <button type="button" aria-expanded={panelOpen} aria-controls="akra-project-progress"
          data-testid="akra-progress-toggle" onClick={() => setPanelOverride(!panelOpen)}>{t(panelOpen ? "akra.focus.hideProgress" : "akra.focus.showProgress")}</button>}
        {context && <button type="button" aria-pressed={map} onClick={() => { setStructure(!map); if (!map && many) setPanelOverride(true); }} data-testid="akra-map-toggle">{t(map ? "akra.map.close" : "akra.map.open")}</button>}
      </div>
      {(watches.decisions.length > 0 || watches.alerts.length > 0) && <nav className="akra-decision-nav akra-decision-single akra-guard-notice" data-testid="akra-guard-notice">
        {watches.decisions.length > 0 && <button type="button" onClick={() => openWatch(watches.decisions[0]!.workId)}>{t("akra.guard.notice", {count: watches.decisions.length})}</button>}
        {watches.alerts.length > 0 && <button type="button" onClick={() => openWatch(watches.alerts[0]!.workId)}>{t("akra.guard.ciNotice", {count: watches.alerts.length})}</button>}
      </nav>}
      {many && <DecisionLinks decisions={humanDecisions} />}
      {!many && (chosen || choices.some(view => view !== latest)) &&
        <select className="akra-work-select" aria-label={t("akra.selectWork")} data-testid="akra-work-select"
          value={chosen?.work.id ?? ""} onChange={event => setSelected(event.target.value)}>
          <option value="">{t("akra.latest")}</option>
          {choices.map(view => <option key={view.work.id} value={view.work.id}>{workProjectName(context, view.work)} · {view.work.goal} · {stageLabel(view, waitingForParallel(view, target, parallel))}</option>)}
        </select>}
      <div className="akra-scroll akra-said" ref={talk} data-testid="akra-talk" onScroll={(event) => {
        const node = event.currentTarget; following.current = node.scrollHeight - node.scrollTop - node.clientHeight < 48;
      }}>
        {!snapshot.said.length && <p className="akra-dim">{t("akra.empty")}</p>}
        {inTalkOrder(snapshot.said).map((line) => <Line many={many} key={line.number} line={line} said={snapshot.said} context={context} source={source} open={openSource} />)}
        {many ? <>
          <DecisionRows decisions={humanDecisions} input={input} />
          {!!technicalDecisions.length && <details className="akra-technical" data-testid="akra-technical">
            <summary>{t("akra.focus.technicalCount", { count: technicalDecisions.length })}
              <span className="akra-dim"> · {[...new Set(technicalDecisions.map(item => item.status))].join(" · ")}</span></summary>
            <div className="akra-options">
              <span className="akra-dim">{t("akra.focus.checkHint")}</span>
              <button type="button" data-testid="akra-hide-all-checks"
                onClick={() => dismissed.change(technicalDecisions.map(item => item.id), true)}>{t("akra.focus.hideChecks")}</button>
            </div>
            <DecisionRows decisions={technicalDecisions} input={input} />
          </details>}
          {!!hiddenChecks.length && <button type="button" className="akra-link" data-testid="akra-restore-checks"
            onClick={() => dismissed.change(hiddenChecks.map(item => item.id), false)}>
            {t("akra.focus.restoreChecks", { count: hiddenChecks.length })}</button>}
        </> : work?.work.questions.map((question) => <Choice key={JSON.stringify([work.work.id, question.id])} workId={work.work.id} question={question} source={source}
          hidden={!!question.decisionId && hidesText(context, work, question.decisionId)} />)}
      </div>
      <form className="akra-composer" onSubmit={(event) => void submit(event)}>
        <div className="akra-line akra-entry"><textarea ref={input} rows={1} value={draft} onChange={(event) => setDraft(event.target.value)}
          aria-label={t("akra.sayTo")} placeholder={t(many ? "akra.many.placeholder" : "akra.placeholder")} data-testid="akra-input"
          {...ime.props}
          onKeyDown={(event) => {
            if (ime.isCommitKey(event, isNewLineKey(event, sendKey))) return;
            if (isSendKey(event, sendKey)) {
              event.preventDefault();
              if (!event.repeat) event.currentTarget.form?.requestSubmit();
            }
          }} />
          {offer ? <button type="button" className="primary" disabled={!offer.submitted && !draft.trim()}
            onClick={() => void sendDraft(source, target, offer.id)}>{t("akra.resend")}</button>
            : <button type="submit" className="primary" title={t("akra.sendShortcut", { key: sendShortcut })} disabled={!draft.trim() || sending || failed === "unknown"} data-testid="akra-send">{t(sending ? "akra.sending" : "akra.say")}</button>}</div>
        {engineSettings && (many ? <details className="akra-focus-settings">
          <summary>{t("akra.focus.modelSettings")}</summary><StageSettings source={engineSettings} />
        </details> : <StageSettings source={engineSettings} />)}
        <Note snapshot={snapshot} source={source} />
        {offer ? <p role="alert" className="akra-resend">{t("akra.notDelivered")} {offer.submitted
          ? offer.submitted.params.text !== draft && t("akra.previousMessage", { text: offer.submitted.params.text })
          : t("akra.reenter")}</p>
          : failed && <p role="alert">{t(failed === "unknown" ? "akra.sendUnknown" : "akra.sendRejected")}</p>}
        {savedDraft && failed !== "unknown" && <div className="akra-line">
          <p className="akra-resend">{t("akra.savedDraft", { text: savedDraft })}</p>
          <button type="button" disabled={sending} onClick={restoreDraft}>{t(draft ? "akra.swapDraft" : "akra.restoreDraft")}</button>
        </div>}
      </form>
    </section>
    {many && watches.chosen && !map ? <WatchSheet key={watches.chosen.work.id} view={watches.chosen} state={watches}
      back={() => { watches.select(undefined); input.current?.focus({ preventScroll: true }); }} />
      : many ? <ProjectTabs snapshot={snapshot} editing={editing} stage={stageLabel} context={context}
      engineSettings={engineSettings} structure={map} onBack={() => { setStructure(false); if (narrow) setPanelOverride(false); input.current?.focus({ preventScroll: true }); }}
      busy={() => !!draft || ime.composing.current || !following.current}>
      {(view, project) => {
        const projectPieces = project && source.context && projectOf(context, project.id) &&
          <ContextList projectId={project.id} context={context} source={source.context} open={openSource} />;
        if (view && !visibleWork(view, project)) return <section className="akra-column akra-sheet" data-testid="akra-sheet" aria-label={t("akra.sheet")}>
          <div className="akra-scroll"><p className="akra-dim">{t("akra.focus.hiddenWork")}</p>
            {view.work.budget.sendsLeft === 0 && <p className="akra-dim">{t("akra.focus.budget")}</p>}</div>
        </section>;
        if (map && context && source.context) return <ContextMap said={snapshot.said} works={view ? [view] : []}
          projects={project ? [project] : []} context={context} source={source.context} />;
        return view ? <Sheet key={view.work.id} view={view} name={label(project)} source={source} context={context}>
          {watches.supported && project?.name && view.work.projectId && view.work.repository?.baseBranch === "dev"
            && (view.work.stage === "done" || watches.cards.some(c => c.workId === view.work.id)) &&
            <button type="button" data-testid="akra-watch-open" onClick={() => openWatch(view.work.id)}>
              {t(watches.cards.some(c => c.workId === view.work.id) ? "akra.guard.manage" : "akra.guard.watchCompletedWork")}
            </button>}
          {project?.name && <Correction snapshot={snapshot} work={view.work} source={source} />}
          {projectPieces}
        </Sheet> : <section className="akra-column akra-sheet" aria-label={t("akra.context.title")}>
          <div className="akra-scroll"><h2>{label(project)}</h2><p className="akra-dim">{t("akra.many.noWork")}</p>{projectPieces}</div>
        </section>;
      }}
    </ProjectTabs> : map && source.context ? <ContextMap said={snapshot.said} works={snapshot.works} context={context} source={source.context} />
      : sheet ? <Sheet parallel={waitingForParallel(sheet, target, parallel) ? parallel : undefined} key={sheet.work.id} view={sheet} source={source} context={context}>{pieces}</Sheet>
      : pieces && <section className="akra-column akra-sheet" aria-label={t("akra.context.title")}><div className="akra-scroll">{pieces}</div></section>}
  </section>;
}
