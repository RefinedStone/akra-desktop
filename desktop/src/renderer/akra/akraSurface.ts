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
  sending: boolean;
  sendFailed: "rejected" | "unknown" | null;
  answers: Readonly<Record<string, "pending" | "sent" | "rejected" | "unknown">>;
  folds: Readonly<Record<string, boolean>>;
}>(() => ({ source: null, openedAt: null, draft: "", sending: false, sendFailed: null, answers: {}, folds: {} }));

/** Explicit opt-in, off by default. Disposal cannot remove a newer binding. */
export function installAkraSurface(source: AkraSurfaceSource): () => void {
  useAkraSurface.setState({ source, openedAt: null, draft: "", sending: false, sendFailed: null, answers: {}, folds: {} });
  return () => {
    if (useAkraSurface.getState().source === source) {
      useAkraSurface.setState({ source: null, openedAt: null, draft: "", sending: false, sendFailed: null, answers: {}, folds: {} });
    }
  };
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
  if (state.source !== source || state.sending || state.sendFailed === "unknown" || !submitted.trim()) return;
  useAkraSurface.setState({ sending: true, sendFailed: null });
  try {
    await source.say({ text: submitted.trim(), workspace });
    if (useAkraSurface.getState().source === source) {
      useAkraSurface.setState((current) => ({ sending: false, draft: current.draft === submitted ? "" : current.draft }));
    }
  } catch (error) {
    if (useAkraSurface.getState().source === source) useAkraSurface.setState({ sending: false, sendFailed: error instanceof AkraWriteNotSent ? "rejected" : "unknown" });
  }
}

export async function answerQuestion(source: AkraSurfaceSource, key: string, params: AnswerParams): Promise<void> {
  const state = useAkraSurface.getState();
  if (state.source !== source || state.answers[key] === "pending" || state.answers[key] === "sent" || state.answers[key] === "unknown") return;
  const record = (status: "pending" | "sent" | "rejected" | "unknown") => {
    if (useAkraSurface.getState().source === source) useAkraSurface.setState((current) => ({ answers: { ...current.answers, [key]: status } }));
  };
  record("pending");
  try { await source.answer(params); record("sent"); }
  catch (error) { record(error instanceof AkraWriteNotSent ? "rejected" : "unknown"); }
}
