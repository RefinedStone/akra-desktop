import { create } from "zustand";

import type { AnswerParams, AssignmentParams, ReadResult, SayParams, StopParams, WorkView } from "../../shared/akraWork";
import { LOCKED_NAME, type Piece } from "../../shared/projectContext";
import type { ContextSource } from "./contextSource";
import { contextFailure, type ContextFailure, type KnownContext, projectOf } from "./contextView";

/** B7's UI seam. C7 supplies the live source; no production source is installed here. */
/** Reject with AkraWriteNotSent only after proving no write was dispatched. Other failures are unknown.
 * C7 must reconcile unknown writes before installing a new source, including after reconnect/restart. */
export interface AkraSurfaceSource {
  prepare?(workspace: string): Promise<unknown>;
  watch?(params: import("../../shared/akraWatch").WatchRequest): Promise<import("../../shared/akraWatch").WatchCard[]>;
  getSnapshot(): ReadResult;
  subscribe(changed: () => void): () => void;
  say(params: SayParams | AssignmentParams, resendId?: string): Promise<void>;
  stop(params: StopParams): Promise<void>;
  answer(params: AnswerParams, resendId?: string): Promise<void>;
  /** Hear the saved words again after a failure. It writes nothing and does not wait for the reply. */
  listen(): Promise<void>;
  /** Open only the already identified room. Never create a room or send a message. */
  openRoom(room: NonNullable<WorkView["dotRoom"]>): Promise<void>;
  /** Project context of the same Gateway. Without it, or while it is off, the screen is the one without context. */
  readonly context?: ContextSource;
}
/** A definitive pre-dispatch rejection, never a transport timeout or lost acknowledgement. */
export class AkraWriteNotSent extends Error {}

/** An offer is valid only for the outstanding row seen by the completed read. */
export interface Resend {
  id: string;
  submitted?: { params: SayParams; revision: number | null };
  optionId?: string;
}

/** 사람이 고치는 중인 맥락 하나이다. `failure` 는 마지막 저장이 되지 않은 까닭이다. */
export interface PieceEdit {
  readonly piece: Piece;
  readonly ask: string;
  readonly text: string;
  readonly saving: boolean;
  readonly failure: ContextFailure | null;
}

export const useAkraSurface = create<{
  source: AkraSurfaceSource | null;
  openedAt: number | null;
  draft: string;
  savedDraft: string;
  draftRevision: number;
  sending: boolean;
  sendFailed: "rejected" | "unknown" | null;
  answers: Readonly<Record<string, "pending" | "sent" | "rejected" | "unknown">>;
  resends: Readonly<Record<string, Resend>>;
  folds: Readonly<Record<string, boolean>>;
  /** 저장하지 않은 고치기이다. 같은 `editOwner` 로 다시 접속하거나 목록에서 사라져도 쓴 글은 남는다. */
  edits: Readonly<Record<string, PieceEdit>>;
  /** 고치기의 주인이다. 다른 Gateway 나 계정에 접속하면 바뀌고, 그때 고치기를 버린다. */
  editOwner: object | null;
}>(() => ({ source: null, openedAt: null, draft: "", savedDraft: "", draftRevision: 0, sending: false, sendFailed: null, answers: {}, resends: {}, folds: {}, edits: {}, editOwner: null }));

let bindingGeneration = 0;

/** Explicit opt-in, off by default. Disposal cannot remove a newer binding, even of the same source. */
export function installAkraSurface(source: AkraSurfaceSource,
  recovered?: Pick<ReturnType<typeof useAkraSurface.getState>, "answers" | "sendFailed" | "draft" | "savedDraft" | "draftRevision" | "resends">, editOwner: object = source): () => void {
  const generation = ++bindingGeneration;
  if (useAkraSurface.getState().editOwner !== editOwner) useAkraSurface.setState({ edits: {}, editOwner });
  useAkraSurface.setState({ source, openedAt: null, draft: "", savedDraft: "", draftRevision: 0, sending: false, sendFailed: null, answers: {}, resends: {}, folds: {}, ...recovered });
  return () => {
    if (bindingGeneration === generation && useAkraSurface.getState().source === source) {
      ++bindingGeneration;
      useAkraSurface.setState({ source: null, openedAt: null, draft: "", savedDraft: "", draftRevision: 0, sending: false, sendFailed: null, answers: {}, resends: {}, folds: {} });
    }
  };
}

/** Count input edits, not text equality: clearing and retyping is a new draft. */
export function setDraft(draft: string): void {
  useAkraSurface.setState((state) => ({ draft, draftRevision: state.draftRevision + 1 }));
}

/** A rejected resend must leave both the original and the newer input editable. */
export function restoreDraft() {
  const state = useAkraSurface.getState();
  if (!state.savedDraft || state.sending || state.sendFailed === "unknown") return;
  useAkraSurface.setState({
    draft: state.savedDraft, savedDraft: state.draft, draftRevision: state.draftRevision + 1, sendFailed: null,
  });
}

export function foldKey(workId: string, partId: string): string {
  return JSON.stringify([workId, partId]);
}

/** A person's choice wins over later server suggestions, also after closing and reopening. */
export function setPartOpen(workId: string, partId: string, open: boolean): void {
  useAkraSurface.setState((state) => ({ folds: { ...state.folds, [foldKey(workId, partId)]: open } }));
}

type Line = ReadResult["said"][number];

/** 늦은 출처를 잇는 말이다. 그 답의 번호를 준다. */
const lateFor = (line: Line) => line.who === "akra" ? line.questionNumber : undefined;

/** 늦은 출처는 그 사이에 다른 답이 나왔어도 자기 답의 바로 뒤에 둔다. */
export const inTalkOrder = (said: readonly Line[]): Line[] =>
  [...said].sort((a, b) => (lateFor(a) ?? a.number) - (lateFor(b) ?? b.number) || a.number - b.number);

/** The latest conversation entry selects the sheet, not a task-kind or stage. A short answer clears it. */
export function activeWork(snapshot: ReadResult): WorkView | null {
  const last = snapshot.said.reduce<Line | null>((latest, line) =>
    lateFor(line) === undefined && (!latest || line.number > latest.number) ? line : latest, null);
  if (!last?.workId) return null;
  return snapshot.works.find(({ work }) => work.id === last.workId) ?? null;
}

// Ordinary submission (including Enter) can never spend a resend offer.
function canSubmit(unknown: boolean, offer: Resend | undefined, resendId?: string) {
  if (!unknown) return resendId === undefined;
  return !!resendId && offer?.id === resendId;
}

/** Submission state outlives the mounted screen, so navigating away cannot send it twice. */
export async function sendDraft(source: AkraSurfaceSource, workspace: string | null, resendId?: string): Promise<void> {
  const state = useAkraSurface.getState();
  if (state.source !== source || state.sending) return;
  if (!canSubmit(state.sendFailed === "unknown", state.resends.say, resendId)) return;
  const original = resendId ? state.resends.say?.submitted : undefined;
  const params = original?.params ?? { text: state.draft, workspace };
  if (!params.text.trim()) return;
  await submit(source, params, original ? original.revision : state.draftRevision, resendId);
}

/** 후보의 단추로 프로젝트를 고른다. 입력하던 글은 보낸 것이 아니므로 지우지 않는다. */
export async function pickProject(source: AkraSurfaceSource, params: Required<SayParams>): Promise<void> {
  const state = useAkraSurface.getState();
  if (state.source !== source || state.sending || state.sendFailed === "unknown") return;
  await submit(source, params, null);
}

/** `revision` 은 보낸 글을 쓴 입력창의 판이다. 입력창에서 보내지 않았으면 null 이다. */
async function submit(source: AkraSurfaceSource, params: SayParams, revision: number | null, resendId?: string): Promise<void> {
  const state = useAkraSurface.getState();
  const generation = bindingGeneration;
  const isCurrent = () => bindingGeneration === generation && useAkraSurface.getState().source === source;
  useAkraSurface.setState({ sending: true, sendFailed: null });
  try {
    await source.say(params, resendId);
    if (isCurrent()) {
      useAkraSurface.setState((current) => ({ sending: false, draft: current.draftRevision === revision && current.draft === state.draft ? "" : current.draft }));
    }
  } catch (error) {
    if (!isCurrent()) return;
    const rejected = error instanceof AkraWriteNotSent;
    useAkraSurface.setState(current => ({
      sending: false, sendFailed: rejected ? "rejected" : "unknown",
      savedDraft: rejected && resendId && revision !== null && current.draft !== params.text ? params.text : current.savedDraft,
    }));
  }
}

export async function answerQuestion(source: AkraSurfaceSource, key: string, params: AnswerParams, resendId?: string): Promise<void> {
  const state = useAkraSurface.getState();
  if (state.source !== source || state.answers[key] === "pending" || state.answers[key] === "sent") return;
  if (!canSubmit(state.answers[key] === "unknown", state.resends[key], resendId)) return;
  const generation = bindingGeneration;
  const record = (status: "pending" | "sent" | "rejected" | "unknown") => {
    if (bindingGeneration === generation && useAkraSurface.getState().source === source) useAkraSurface.setState((current) => ({ answers: { ...current.answers, [key]: status } }));
  };
  record("pending");
  try { await source.answer(params, resendId); record("sent"); }
  catch (error) { record(error instanceof AkraWriteNotSent ? "rejected" : "unknown"); }
}

export const pieceKey = ({ projectId, id }: Pick<Piece, "projectId" | "id">): string => JSON.stringify([projectId, id]);

/** 화면에 보일 고치기이다. 잠긴 프로젝트의 것은 남겨 두고 보이지 않는다. 꺼졌으면 그 때문에 저장하지 못한 것만 보인다. */
export function shownEdits(edits: Readonly<Record<string, PieceEdit>>, context: KnownContext): PieceEdit[] {
  if (context === undefined || context?.stale) return [];
  return Object.values(edits).filter(({ piece, failure }) => context ? projectOf(context, piece.projectId)?.locked === false : failure === "akra.context.failed.off");
}

function changeEdit(key: string, change: Partial<PieceEdit>): void {
  useAkraSurface.setState(({ edits }) => edits[key] ? { edits: { ...edits, [key]: { ...edits[key], ...change } } } : {});
}

export function startEdit(piece: Piece): void {
  useAkraSurface.setState(({ edits }) => ({ edits: { ...edits, [pieceKey(piece)]: { piece, ask: piece.ask ?? "", text: piece.text, saving: false, failure: null } } }));
}

export function typeEdit(key: string, written: Partial<Pick<PieceEdit, "ask" | "text">>): void {
  changeEdit(key, written);
}

export function endEdit(key: string): void {
  useAkraSurface.setState(({ edits: { [key]: _ended, ...edits } }) => ({ edits }));
}

/** 되지 않으면 쓴 글과 까닭이 남는다. 다시 저장하면 그때의 목록에 있는 판으로 보낸다. */
export async function saveEdit(source: ContextSource, key: string): Promise<void> {
  const { edits: { [key]: edit }, editOwner } = useAkraSurface.getState();
  if (!edit || edit.saving) return;
  const { id: pieceId, projectId, kind } = edit.piece;
  const context = source.getSnapshot(), project = projectOf(context, projectId);
  if (context?.stale || project?.locked) return;
  if (!project) return changeEdit(key, { failure: context ? "akra.context.failed.missing" : context === null ? "akra.context.failed.off" : "akra.context.failed.unknown" });
  const ask = kind === "decision" ? edit.ask.trim() : null, text = edit.text.trim();
  // 고치는 동안 다른 이름을 가렸으면 Gateway 는 표시가 어느 이름인지 모른다.
  const shown = context?.pieces.find(({ piece }) => pieceKey(piece) === key)?.piece;
  if (shown && (shown.text !== edit.piece.text || shown.ask !== edit.piece.ask) && `${ask}\n${text}`.includes(LOCKED_NAME))
    return changeEdit(key, { failure: "akra.context.failed.hidden" });
  changeEdit(key, { saving: true, failure: null });
  try {
    await source.edit({ piece: { pieceId, projectId }, ask, text, expectedGeneration: project.generation });
    if (useAkraSurface.getState().editOwner === editOwner) endEdit(key);
  } catch (error) {
    if (useAkraSurface.getState().editOwner !== editOwner) return;
    const failure = contextFailure(error);
    const now = source.getSnapshot()?.pieces.find(({ piece }) => pieceKey(piece) === key)?.piece;
    // 답은 못 받았지만 다시 읽은 목록에 쓴 글이 있으면 저장된 것이다.
    if (failure === "akra.context.failed.unknown" && now?.text === text && now.ask === ask) endEdit(key);
    else changeEdit(key, { saving: false, failure });
  }
}
