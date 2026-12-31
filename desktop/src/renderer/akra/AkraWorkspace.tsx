import { useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type FormEvent, type ReactNode } from "react";

import type { Question, ReadResult, Said, WorkView } from "../../shared/akraWork";
import { t } from "../../shared/i18n";
import { codexTooOldNote } from "../session/codexVersion";
import type { ListContextResult } from "../../shared/projectContext";
import { isNewLineKey, isSendKey } from "../conversation/composerKeys";
import { useCompositionCommit } from "../conversation/useCompositionCommit";
import { useSettings } from "../session/settingsStore";
import { MOD_KEY } from "../session/modifierKey";
import { activeWork, answerQuestion, inTalkOrder, restoreDraft, sendDraft, setDraft, foldKey, setPartOpen, shownEdits, useAkraSurface, type AkraSurfaceSource } from "./akraSurface";
import { Candidates, ContextList, ContextMap, ReadContext, type OpenSource } from "./AkraContext";
import { hidesText, type KnownContext, projectOf, saidNumber, talkedProjects, talkPlace, workProjectName } from "./contextView";
import { SheetBody } from "./SheetBody";
import "./akra.css";

const MAX_INPUT_HEIGHT_PX = 220;
const STAGE_LABEL = { deciding: "akra.stage.deciding", doing: "akra.stage.doing", checking: "akra.stage.checking", done: "akra.stage.done", stopped: "akra.stage.stopped" } as const;

function stageLabel(view: WorkView): string {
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

function Sheet({ view, source, context, children }: { view: WorkView; source: AkraSurfaceSource; context: KnownContext; children?: ReactNode }) {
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
      <div className="akra-line"><h2 className="akra-goal akra-grow">{work.goal}</h2>
        {dotRoom && <button type="button" className="akra-link" disabled={opening} onClick={() => void openRoom()} data-testid="akra-open-room">{t("akra.openRoom")}</button>}
      </div>
      <p className="akra-dim">{workProjectName(context, work)}</p>
      <div className="akra-line">
        <p className="akra-state akra-grow" data-testid="akra-stage" role="status">{stageLabel(view)}</p>
        <StopWork key={JSON.stringify([work.id, work.revision])} view={view} source={source} />
      </div>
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
    <p className="akra-dim" role="status" data-testid="akra-note">{failed && snapshot.oldCodex ? codexTooOldNote(snapshot.oldCodex) : t(text)}</p>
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
function Line({ line, said, context, source, open }: { line: Said; said: readonly Said[]; context: ListContextResult | null | undefined; source: AkraSurfaceSource; open: OpenSource }) {
  const text = <p className={line.who === "me" ? "akra-me" : "akra-reply"} data-said={line.number}>{line.text}</p>;
  if (!context) return text;
  return <>
    {line.projectCandidates?.length ? <Candidates ask={line} said={said} context={context} source={source}>{text}</Candidates> : text}
    {!!line.readPieces?.length && <ReadContext pieces={line.readPieces} context={context} open={open} />}
  </>;
}

const noContext = () => null;
const noChanges = () => () => undefined;

export function AkraWorkspace({ source, workspace, picker }: {
  source: AkraSurfaceSource;
  /** 새 일은 이 폴더의 저장소에 적힌다. 없으면 Akra 는 일을 받지 못한다. */
  workspace: string | null;
  /** `workspace` 를 고르는 곳이다. */
  picker?: ReactNode;
}) {
  const snapshot = useSyncExternalStore(source.subscribe, source.getSnapshot, source.getSnapshot);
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
  const context = useSyncExternalStore(source.context?.subscribe ?? noChanges, source.context?.getSnapshot ?? noContext, source.context?.getSnapshot ?? noContext);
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
  const map = structure && !!context;
  // 고치는 중이면 그 프로젝트에 머문다. 새 답이 와도 쓰던 글이 화면에서 사라지지 않는다.
  const edits = useAkraSurface((state) => state.edits);
  const contextProject = shownEdits(edits, context)[0]?.piece.projectId ?? talkedProjects(snapshot.said).find((id) => projectOf(context, id));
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
  const questions = work?.work.questions;
  useEffect(() => { if (following.current) talk.current?.scrollTo({ top: talk.current.scrollHeight }); }, [snapshot.said, questions, context]);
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
    void sendDraft(source, workspace);
  };
  const pieces = contextProject !== undefined && source.context && <ContextList projectId={contextProject} context={context} source={source.context} open={openSource} />;
  return <section className={map ? "akra-workspace akra-map" : sheet || pieces ? "akra-workspace" : "akra-workspace akra-alone"} data-testid="akra-workspace">
    <section className="akra-column akra-talk" aria-label={t("akra.conversation")}>
      <div className="akra-head"><h2>{t("akra.name")}</h2>
        <div className="home-pickers" data-testid="akra-project">{picker}</div>
        {context && <button type="button" aria-pressed={map} onClick={() => setStructure(!map)} data-testid="akra-map-toggle">{t(map ? "akra.map.close" : "akra.map.open")}</button>}
      </div>
      {(chosen || choices.some(view => view !== latest)) &&
        <select className="akra-work-select" aria-label={t("akra.selectWork")} data-testid="akra-work-select"
          value={chosen?.work.id ?? ""} onChange={event => setSelected(event.target.value)}>
          <option value="">{t("akra.latest")}</option>
          {choices.map(view => <option key={view.work.id} value={view.work.id}>{workProjectName(context, view.work)} · {view.work.goal} · {stageLabel(view)}</option>)}
        </select>}
      <div className="akra-scroll akra-said" ref={talk} data-testid="akra-talk" onScroll={(event) => {
        const node = event.currentTarget; following.current = node.scrollHeight - node.scrollTop - node.clientHeight < 48;
      }}>
        {!snapshot.said.length && <p className="akra-dim">{t("akra.empty")}</p>}
        {inTalkOrder(snapshot.said).map((line) => <Line key={line.number} line={line} said={snapshot.said} context={context} source={source} open={openSource} />)}
        {work?.work.questions.map((question) => <Choice key={JSON.stringify([work.work.id, question.id])} workId={work.work.id} question={question} source={source}
          hidden={!!question.decisionId && hidesText(context, work, question.decisionId)} />)}
      </div>
      <form className="akra-composer" onSubmit={(event) => void submit(event)}>
        <div className="akra-line akra-entry"><textarea ref={input} rows={1} value={draft} onChange={(event) => setDraft(event.target.value)}
          aria-label={t("akra.sayTo")} placeholder={t("akra.placeholder")} data-testid="akra-input"
          {...ime.props}
          onKeyDown={(event) => {
            if (ime.isCommitKey(event, isNewLineKey(event, sendKey))) return;
            if (isSendKey(event, sendKey)) {
              event.preventDefault();
              if (!event.repeat) event.currentTarget.form?.requestSubmit();
            }
          }} />
          {offer ? <button type="button" className="primary" disabled={!offer.submitted && !draft.trim()}
            onClick={() => void sendDraft(source, workspace, offer.id)}>{t("akra.resend")}</button>
            : <button type="submit" className="primary" title={t("akra.sendShortcut", { key: sendShortcut })} disabled={!draft.trim() || sending || failed === "unknown"} data-testid="akra-send">{t(sending ? "akra.sending" : "akra.say")}</button>}</div>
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
    {map && source.context ? <ContextMap said={snapshot.said} works={snapshot.works} context={context} source={source.context} />
      : sheet ? <Sheet key={sheet.work.id} view={sheet} source={source} context={context}>{pieces}</Sheet>
      : pieces && <section className="akra-column akra-sheet" aria-label={t("akra.context.title")}><div className="akra-scroll">{pieces}</div></section>}
  </section>;
}
