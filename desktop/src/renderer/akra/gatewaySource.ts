import { AKRA_WORK_CHANGED, AKRA_WORK_METHODS as methods, type AnswerParams, type ReadResult, type Said, type SayParams, type SayResult, type WorkView } from "../../shared/akraWork";
import { isDefiniteRejection, JsonRpcError, type JsonRpcClient } from "../rpc/jsonRpcClient";
import { AkraWriteNotSent, installAkraSurface, useAkraSurface, type AkraSurfaceSource } from "./akraSurface";

type Room = NonNullable<WorkView["dotRoom"]>;
type Client = Pick<JsonRpcClient, "requestBounded" | "onNotification">;
type Journal = Pick<Storage, "getItem" | "setItem">;
export interface AkraSessionDraft {
  text: string;
  revision: number;
  submitted?: { id: string; revision: number };
}
type Pending = { key: string; after: number; fingerprint: string; id: string };
class UnconfirmedWrite extends Error {}
const storageKey = "akra.work.outstanding.v1";
const waitMs = 25_000;

// Keep conversation text out of localStorage. A1 has no client write ID.
// Positive evidence can clear a lock, absence from a read never can.
async function fingerprint(text: string, scope: string | null) {
  const data = new TextEncoder().encode(JSON.stringify([text, scope]));
  return Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", data)), byte => byte.toString(16).padStart(2, "0")).join("");
}

function pending(storage: Journal): Pending[] {
  const value: unknown = JSON.parse(storage.getItem(storageKey) ?? "[]");
  if (!Array.isArray(value) || !value.every(row => row && typeof row.id === "string" && typeof row.key === "string"
    && typeof row.fingerprint === "string" && Number.isSafeInteger(row.after))) throw new Error("Invalid Akra write journal");
  return value as Pending[];
}

function remove(storage: Journal, id: string) {
  storage.setItem(storageKey, JSON.stringify(pending(storage).filter(row => row.id !== id)));
}

function combine(previous: ReadResult, next: ReadResult): ReadResult {
  if (!Array.isArray(next?.said) || !Array.isArray(next.works)) throw new Error("Invalid Akra snapshot");
  const lines = new Map(previous.said.map(line => [line.number, line]));
  for (const line of next.said) {
    if (!Number.isSafeInteger(line.number) || line.number <= 0 || typeof line.text !== "string") throw new Error("Invalid speech number");
    lines.set(line.number, line);
  }
  return { works: next.works, said: [...lines.values()].sort((a, b) => a.number - b.number) };
}

async function observed(row: Pending, snapshot: ReadResult): Promise<boolean> {
  const question = row.key === "say" ? null : JSON.parse(row.key) as [string, string];
  if (question) {
    const work = snapshot.works.find(view => view.work.id === question[0])?.work;
    if (!work || work.questions.some(q => q.id === question[1])) return false;
  }
  const candidates = snapshot.said.filter(line => line.number > row.after && line.who === "me" && (!question || line.workId === question[0]));
  const matches = async (line: Said) => (await fingerprint(line.text, question ? line.workId : line.workspace)) === row.fingerprint;
  for (const line of candidates) if (await matches(line)) return true;
  return false;
}

/** One local, initialized Gateway connection. Subscribe before the first
 * read, serialize reads, and coalesce notifications received in flight. */
export function connectAkra(client: Client, open: (room: Room) => Promise<void>, storage: Journal = localStorage,
  draft: AkraSessionDraft = { text: "", revision: 0 }): () => void {
  let snapshot: ReadResult = { said: [], works: [] };
  let disposed = false, reading = false, dirty = false;
  let uninstall: (() => void) | undefined;
  const listeners = new Set<() => void>();
  const sending = new Set<string>();

  const after = () => snapshot.said.at(-1)?.number ?? 0;
  const isCurrent = () => !disposed && useAkraSurface.getState().source === source;

  async function reconcile(next: ReadResult) {
    for (const row of pending(storage)) {
      if (sending.has(row.id) || !await observed(row, next) || disposed) continue;
      remove(storage, row.id);
      if (row.key === "say" && draft.submitted?.id === row.id && draft.submitted.revision === draft.revision) draft.text = "";
      if (!isCurrent()) continue;
      if (row.key === "say") {
        useAkraSurface.setState(state => ({
          sendFailed: null, draft: draft.submitted?.id === row.id && draft.submitted.revision === state.draftRevision ? "" : state.draft,
        }));
        if (draft.submitted?.id === row.id) delete draft.submitted;
      } else {
        useAkraSurface.setState(state => ({ answers: { ...state.answers, [row.key]: "sent" } }));
      }
    }
  }

  async function refresh() {
    dirty = true;
    if (reading || disposed) return;
    reading = true;
    try {
      while (dirty && !disposed) {
        dirty = false;
        const delta = await client.requestBounded<ReadResult>(methods.read, { after: after() }, waitMs);
        if (disposed) return;
        const next = combine(snapshot, delta);
        await reconcile(next);
        if (disposed) return;
        snapshot = next;
        if (!uninstall) {
          const locks = pending(storage);
          uninstall = installAkraSurface(source, {
            draft: draft.text, draftRevision: draft.revision,
            sendFailed: locks.some(row => row.key === "say") ? "unknown" : null,
            answers: Object.fromEntries(locks.filter(row => row.key !== "say").map(row => [row.key, "unknown" as const])),
          });
        }
        listeners.forEach(listener => listener());
      }
    } catch (error) {
      if (error instanceof JsonRpcError && error.code === -32601) dispose();
      // Keep the last good state on transient failures. Only another change
      // or a new connection can wake this reader.
    } finally {
      reading = false;
      if (dirty && !disposed) void refresh();
    }
  }

  async function write(key: string, params: SayParams | AnswerParams, text: string, scope: string | null) {
    const revision = useAkraSurface.getState().draftRevision;
    let row: Pending;
    try {
      row = { key, after: after(), id: crypto.randomUUID(), fingerprint: await fingerprint(text, scope) };
      if (!isCurrent()) throw new AkraWriteNotSent();
      const rows = pending(storage);
      if (rows.some(item => item.key === key)) throw new UnconfirmedWrite();
      storage.setItem(storageKey, JSON.stringify([...rows, row]));
    } catch (error) {
      if (error instanceof UnconfirmedWrite) throw error;
      throw new AkraWriteNotSent();
    }
    sending.add(row.id);
    if (key === "say") draft.submitted = { id: row.id, revision };
    try {
      const result = await client.requestBounded<SayResult>(key === "say" ? methods.say : methods.answer, params, waitMs);
      if (!Number.isSafeInteger(result?.number) || result.number <= row.after) throw new Error("Invalid Akra acknowledgement");
      remove(storage, row.id);
      if (draft.submitted?.id === row.id) delete draft.submitted;
    } catch (error) {
      if (isDefiniteRejection(error)) {
        remove(storage, row.id);
        if (draft.submitted?.id === row.id) delete draft.submitted;
        throw new AkraWriteNotSent();
      }
      throw error;
    } finally {
      sending.delete(row.id);
      // Handles a notification arriving before its write response, including
      // a lost acknowledgement. Never repeat a write.
      if (!disposed) void refresh();
    }
  }

  const source: AkraSurfaceSource = {
    getSnapshot: () => snapshot,
    subscribe(listener) { listeners.add(listener); return () => listeners.delete(listener); },
    say: params => write("say", params, params.text, params.workspace),
    async answer(params) {
      const question = snapshot.works.find(view => view.work.id === params.workId)?.work.questions.find(q => q.id === params.questionId);
      const choice = question?.options.find(o => o.id === params.optionId);
      if (!choice) throw new AkraWriteNotSent();
      return write(JSON.stringify([params.workId, params.questionId]), params, choice.label, params.workId);
    },
    async openRoom(room) {
      if (!room.dotId || !room.roomId || !isCurrent() || !snapshot.works.some(view => view.dotRoom?.dotId === room.dotId && view.dotRoom.roomId === room.roomId)) throw new Error("Unknown Akra room");
      await open(room);
    },
  };
  const unsubscribe = client.onNotification(method => { if (method === AKRA_WORK_CHANGED) void refresh(); });
  function dispose() {
    if (isCurrent()) {
      const state = useAkraSurface.getState();
      draft.text = state.draft;
      draft.revision = state.draftRevision;
    }
    disposed = true;
    unsubscribe();
    uninstall?.();
    listeners.clear();
  }
  void refresh();
  return dispose;
}
