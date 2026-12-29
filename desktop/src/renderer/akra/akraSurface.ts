import { create } from "zustand";

import type { AnswerParams, ReadResult, SayParams, WorkView } from "../../shared/akraWork";

/** B7's UI seam. C7 supplies the live source; no production source is installed here. */
/** Reject with AkraWriteNotSent only after proving no write was dispatched. Other failures are unknown.
 * C7 must reconcile unknown writes before installing a new source, including after reconnect/restart. */
export interface AkraSurfaceSource {
  getSnapshot(): ReadResult;
  subscribe(changed: () => void): () => void;
  say(params: SayParams): Promise<void>;
  answer(params: AnswerParams): Promise<void>;
  /** Open only the already identified room. Never create a room or send a message. */
  openRoom(room: NonNullable<WorkView["dotRoom"]>): Promise<void>;
}
/** A definitive pre-dispatch rejection, never a transport timeout or lost acknowledgement. */
export class AkraWriteNotSent extends Error {}

export const useAkraSurface = create<{
  source: AkraSurfaceSource | null;
  openedAt: number | null;
  draft: string;
  draftRevision: number;
  sending: boolean;
  sendFailed: "rejected" | "unknown" | null;
  answers: Readonly<Record<string, "pending" | "sent" | "rejected" | "unknown">>;
  folds: Readonly<Record<string, boolean>>;
}>(() => ({ source: null, openedAt: null, draft: "", draftRevision: 0, sending: false, sendFailed: null, answers: {}, folds: {} }));

let bindingGeneration = 0;

/** Explicit opt-in, off by default. Disposal cannot remove a newer binding, even of the same source. */
export function installAkraSurface(source: AkraSurfaceSource,
  recovered?: Pick<ReturnType<typeof useAkraSurface.getState>, "answers" | "sendFailed" | "draft" | "draftRevision">): () => void {
  const generation = ++bindingGeneration;
  useAkraSurface.setState({ source, openedAt: null, draft: "", draftRevision: 0, sending: false, sendFailed: null, answers: {}, folds: {}, ...recovered });
  return () => {
    if (bindingGeneration === generation && useAkraSurface.getState().source === source) {
      ++bindingGeneration;
      useAkraSurface.setState({ source: null, openedAt: null, draft: "", draftRevision: 0, sending: false, sendFailed: null, answers: {}, folds: {} });
    }
  };
}

/** Count input edits, not text equality: clearing and retyping is a new draft. */
export function setDraft(draft: string): void {
  useAkraSurface.setState((state) => ({ draft, draftRevision: state.draftRevision + 1 }));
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

/** Submission state outlives the mounted screen, so navigating away cannot send it twice. */
export async function sendDraft(source: AkraSurfaceSource, workspace: string | null): Promise<void> {
  const state = useAkraSurface.getState();
  const submitted = state.draft;
  const generation = bindingGeneration;
  const isCurrent = () => bindingGeneration === generation && useAkraSurface.getState().source === source;
  if (state.source !== source || state.sending || state.sendFailed === "unknown" || !submitted.trim()) return;
  useAkraSurface.setState({ sending: true, sendFailed: null });
  try {
    await source.say({ text: submitted.trim(), workspace });
    if (isCurrent()) {
      useAkraSurface.setState((current) => ({ sending: false, draft: current.draftRevision === state.draftRevision && current.draft === submitted ? "" : current.draft }));
    }
  } catch (error) {
    if (isCurrent()) useAkraSurface.setState({ sending: false, sendFailed: error instanceof AkraWriteNotSent ? "rejected" : "unknown" });
  }
}

export async function answerQuestion(source: AkraSurfaceSource, key: string, params: AnswerParams): Promise<void> {
  const state = useAkraSurface.getState();
  if (state.source !== source || state.answers[key] === "pending" || state.answers[key] === "sent" || state.answers[key] === "unknown") return;
  const generation = bindingGeneration;
  const record = (status: "pending" | "sent" | "rejected" | "unknown") => {
    if (bindingGeneration === generation && useAkraSurface.getState().source === source) useAkraSurface.setState((current) => ({ answers: { ...current.answers, [key]: status } }));
  };
  record("pending");
  try { await source.answer(params); record("sent"); }
  catch (error) { record(error instanceof AkraWriteNotSent ? "rejected" : "unknown"); }
}
