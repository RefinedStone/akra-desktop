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

// Mutations across main windows share one Web Lock. The highest confirmed
// write is a floor for *evidence*, never the cursor for reading the transcript.
interface JournalState { confirmed: number; rows: Pending[] }

function readJournal(storage: Journal): JournalState {
  const state: JournalState = JSON.parse(storage.getItem(storageKey) ?? '{"confirmed":0,"rows":[]}');
  if (!Number.isSafeInteger(state?.confirmed) || !Array.isArray(state.rows) || !state.rows.every(row => row && typeof row.id === "string"
    && typeof row.key === "string" && typeof row.fingerprint === "string" && Number.isSafeInteger(row.after))) throw new Error("Invalid Akra write journal");
  return state;
}

async function update(storage: Journal, change: (state: JournalState) => void) {
  const apply = () => {
    const state = readJournal(storage);
    change(state);
    storage.setItem(storageKey, JSON.stringify(state));
  };
  if (globalThis.navigator?.locks) await navigator.locks.request(storageKey, apply);
  else apply();
}

function settle(storage: Journal, id: string, number: number) {
  return update(storage, state => {
    state.confirmed = Math.max(state.confirmed, number);
    state.rows = state.rows.filter(row => row.id !== id);
  });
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

async function observed(row: Pending, snapshot: ReadResult): Promise<number> {
  const question = row.key === "say" ? null : JSON.parse(row.key) as [string, string];
  if (question) {
    const work = snapshot.works.find(view => view.work.id === question[0])?.work;
    if (!work || work.questions.some(q => q.id === question[1])) return 0;
  }
  const candidates = snapshot.said.filter(line => line.number > row.after && line.who === "me" && (!question || line.workId === question[0]));
  const matches = async (line: Said) => (await fingerprint(line.text, question ? line.workId : line.workspace)) === row.fingerprint;
  for (const line of candidates) if (await matches(line)) return line.number;
  return 0;
}

/** One local, initialized Gateway connection. Subscribe before the first
 * read, serialize reads, and coalesce notifications received in flight. */
export function connectAkra(client: Client, open: (room: Room) => Promise<void>, storage: Journal = localStorage,
  sessionDraft?: AkraSessionDraft): () => void {
  const draft: AkraSessionDraft = sessionDraft ?? { text: "", revision: 0 };
  let snapshot: ReadResult = { said: [], works: [] };
  let disposed = false, reading = false, dirty = false;
  let uninstall: (() => void) | undefined;
  const listeners = new Set<() => void>();
  const sending = new Set<string>();
  // Other windows may confirm a row while this window is waiting for its
  // own RPC. Retain a copy until this reader sees the matching line too.
  const tracked = new Map<string, Pending>();
  let retry: ReturnType<typeof setTimeout> | undefined;
  let retries = 0;

  const after = () => snapshot.said.at(-1)?.number ?? 0;
  const isCurrent = () => !disposed && useAkraSurface.getState().source === source;

  async function reconcile(next: ReadResult) {
    const shared = readJournal(storage).rows;
    for (const row of shared) tracked.set(row.id, row);
    for (const row of tracked.values()) {
      if (sending.has(row.id)) continue;
      const number = await observed(row, next);
      if (!number || disposed) continue;
      if (shared.some(other => other.id === row.id)) await settle(storage, row.id, number);
      tracked.delete(row.id);
      if (disposed || readJournal(storage).rows.some(other => other.key === row.key)) continue;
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
    clearTimeout(retry);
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
        retries = 0;
        if (!uninstall) {
          const locks = readJournal(storage).rows;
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
      else if (!disposed && !dirty && retries < 2) {
        retry = setTimeout(() => void refresh(), 200 * ++retries);
      }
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
      await update(storage, state => {
        if (!isCurrent()) throw new AkraWriteNotSent();
        const other = state.rows.find(item => item.key === key);
        if (other) {
          tracked.set(other.id, other);
          throw new UnconfirmedWrite();
        }
        row.after = Math.max(after(), state.confirmed);
        state.rows.push(row);
      });
    } catch (error) {
      if (error instanceof UnconfirmedWrite) throw error;
      throw new AkraWriteNotSent();
    }
    if (!isCurrent()) {
      await settle(storage, row.id, 0);
      throw new AkraWriteNotSent();
    }
    tracked.set(row.id, row);
    sending.add(row.id);
    if (key === "say") draft.submitted = { id: row.id, revision };
    try {
      const result = await client.requestBounded<SayResult>(key === "say" ? methods.say : methods.answer, params, waitMs);
      if (!Number.isSafeInteger(result?.number) || result.number <= row.after) throw new Error("Invalid Akra acknowledgement");
      await settle(storage, row.id, result.number);
      tracked.delete(row.id);
      if (draft.submitted?.id === row.id) delete draft.submitted;
    } catch (error) {
      if (isDefiniteRejection(error)) {
        await settle(storage, row.id, 0);
        tracked.delete(row.id);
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
  // The session is also compiled in the headless test target.
  type StorageListener = (event: { key: string | null }) => void;
  const events = globalThis as { addEventListener?(name: "storage", listener: StorageListener): void;
    removeEventListener?(name: "storage", listener: StorageListener): void };
  const onStorage: StorageListener = event => {
    if (event.key === storageKey && tracked.size > 0) void refresh();
  };
  events.addEventListener?.("storage", onStorage);
  function dispose() {
    clearTimeout(retry);
    events.removeEventListener?.("storage", onStorage);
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
