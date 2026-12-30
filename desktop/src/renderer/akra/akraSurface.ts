import { create } from "zustand";

import type { AnswerParams, ReadResult, SayParams, StopParams, WorkView } from "../../shared/akraWork";

/** B7's UI seam. C7 supplies the live source; no production source is installed here. */
/** Reject with AkraWriteNotSent only after proving no write was dispatched. Other failures are unknown.
 * C7 must reconcile unknown writes before installing a new source, including after reconnect/restart. */
export interface AkraSurfaceSource {
  getSnapshot(): ReadResult;
  subscribe(changed: () => void): () => void;
  say(params: SayParams, resendId?: string): Promise<void>;
  stop(params: StopParams): Promise<void>;
  answer(params: AnswerParams, resendId?: string): Promise<void>;
  /** Hear the saved words again after a failure. It writes nothing and does not wait for the reply. */
  listen(): Promise<void>;
  /** Open only the already identified room. Never create a room or send a message. */
  openRoom(room: NonNullable<WorkView["dotRoom"]>): Promise<void>;
}
/** A definitive pre-dispatch rejection, never a transport timeout or lost acknowledgement. */
export class AkraWriteNotSent extends Error {}

/** An offer is valid only for the outstanding row seen by the completed read. */
export interface Resend {
  id: string;
  submitted?: { params: SayParams; revision: number };
  optionId?: string;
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
}>(() => ({ source: null, openedAt: null, draft: "", savedDraft: "", draftRevision: 0, sending: false, sendFailed: null, answers: {}, resends: {}, folds: {} }));

let bindingGeneration = 0;

/** Explicit opt-in, off by default. Disposal cannot remove a newer binding, even of the same source. */
export function installAkraSurface(source: AkraSurfaceSource,
  recovered?: Pick<ReturnType<typeof useAkraSurface.getState>, "answers" | "sendFailed" | "draft" | "savedDraft" | "draftRevision" | "resends">): () => void {
  const generation = ++bindingGeneration;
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

/** The latest conversation entry selects the sheet, not a task-kind or stage. A short answer clears it. */
export function activeWork(snapshot: ReadResult): WorkView | null {
  const last = snapshot.said.reduce<ReadResult["said"][number] | null>((latest, line) =>
    !latest || line.number > latest.number ? line : latest, null);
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
  const revision = original?.revision ?? state.draftRevision;
  if (!params.text.trim()) return;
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
      savedDraft: rejected && resendId && current.draft !== params.text ? params.text : current.savedDraft,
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
