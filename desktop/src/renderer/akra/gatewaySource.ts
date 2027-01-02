import { AKRA_WORK_CHANGED, AKRA_WORK_METHODS as methods, LISTENING, type AnswerParams, type AssignmentParams, type ReadResult, type SayParams, type SayResult, type StopResult, type WorkView } from "../../shared/akraWork";
import { PROJECT_CHANGED, type ProjectChanged } from "../../shared/projectContext";
import { isDefiniteRejection, JsonRpcError, type JsonRpcClient } from "../rpc/jsonRpcClient";
import { AkraWriteNotSent, installAkraSurface, useAkraSurface, type AkraSurfaceSource, type Resend } from "./akraSurface";
import { currentAssignment } from "./manyProjects";
import { connectContext, type ContextSource } from "./contextSource";

type Room = NonNullable<WorkView["dotRoom"]>;
type Client = Pick<JsonRpcClient, "requestBounded" | "onNotification">;
type Journal = Pick<Storage, "getItem" | "setItem">;
/** 한 Gateway 와 계정에서 쓰던 글이다. 그것이 바뀌면 DesktopSession 이 새 객체를 준다. */
export interface AkraSessionDraft {
  text: string;
  savedDraft?: string;
  revision: number;
  submitted?: { id: string; revision: number | null; params: SayParams };
}
type Pending = { key: string; after: number; fingerprint: string; id: string };
class UnconfirmedWrite extends Error {}
const storageKey = "akra.work.outstanding.v1";
const waitMs = 25_000;
const writeLock = (key: string) => `${storageKey}/${key}`;

// Keep conversation text out of localStorage. A1 has no client write ID.
// Only positive evidence clears a row automatically. An explicit resend replaces it by ID.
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
  // Return a rejected promise on a stale row so the lock is released on all runtimes.
  const apply = async () => {
    const state = readJournal(storage);
    change(state);
    storage.setItem(storageKey, JSON.stringify(state));
  };
  if (globalThis.navigator?.locks) await navigator.locks.request(storageKey, apply);
  else await apply();
}

function settle(storage: Journal, id: string, number: number) {
  return update(storage, state => {
    state.confirmed = Math.max(state.confirmed, number);
    state.rows = state.rows.filter(row => row.id !== id);
  });
}

function combine(previous: ReadResult, next: ReadResult): ReadResult {
  if (!Array.isArray(next?.said) || !Array.isArray(next.works)) throw new Error("Invalid Akra snapshot");
  if (next.projects !== undefined && (!Array.isArray(next.projects) || !Array.isArray(next.parts) ||
      !next.others || !Number.isSafeInteger(next.lockChanges) || next.lockChanges! < 0)) throw new Error("Invalid project snapshot");
  const proofs = { ...previous.deliveryProofs };
  const lines = new Map(previous.said.map(line => [line.number, line]));
  for (const line of next.said) {
    if (!Number.isSafeInteger(line.number) || line.number <= 0 || typeof line.text !== "string") throw new Error("Invalid speech number");
    lines.set(line.number, line);
    // 본문과 함께 교체한다. 겹쳐 읽은 번호에 옛 폴더의 확인을 남기지 않는다.
    const proof = next.projects && next.deliveryProofs?.[line.number];
    if (proof !== undefined && line.who === "me" && line.workspace === null) proofs[line.number] = proof;
    else delete proofs[line.number];
  }
  return {
    answering: next.answering === true, listening: LISTENING.find(state => state === next.listening),
    oldCodex: typeof next.oldCodex === "string" ? next.oldCodex : undefined,
    listenFailure: next.listenFailure,
    listenFailureVersion: next.listenFailureVersion,
    // 말만 증분이다. 빈 탭은 켜짐이고 네 칸이 없을 때만 이전 화면이다.
    ...(next.projects !== undefined && { projects: next.projects, others: next.others, lockChanges: next.lockChanges, parts: next.parts }),
    ...(Object.keys(proofs).length > 0 && { deliveryProofs: proofs }),
    works: next.works, said: [...lines.values()].sort((a, b) => a.number - b.number),
  };
}

async function observed(row: Pending, snapshot: ReadResult): Promise<number> {
  const question = row.key === "say" ? null : JSON.parse(row.key) as [string, string];
  if (question) {
    const work = snapshot.works.find(view => view.work.id === question[0])?.work;
    if (!work || work.questions.some(q => q.id === question[1])) return 0;
  }
  const candidates = snapshot.said.filter(line => line.number > row.after && line.who === "me" && (!question || line.workId === question[0]));
  for (const line of candidates) {
    // 가린 폴더는 폴더 없이 보낸 말과 다르다. 질문의 답은 언제나 일 번호로 확인한다.
    const proof = question ? undefined : snapshot.deliveryProofs?.[line.number];
    const actual = proof ?? await fingerprint(line.text, question ? line.workId : line.workspace);
    if (actual === row.fingerprint) return line.number;
  }
  return 0;
}

/** One local, initialized Gateway connection. Subscribe before the first
 * read, serialize reads, and coalesce notifications received in flight. */
export function connectAkra(client: Client, open: (room: Room) => Promise<void>, storage: Journal = localStorage,
  sessionDraft?: AkraSessionDraft, openTalk: ContextSource["openTalk"] = async () => false): () => void {
  const draft: AkraSessionDraft = sessionDraft ?? { text: "", revision: 0 };
  let snapshot: ReadResult = { said: [], works: [] };
  let disposed = false, reading = false, dirty = false;
  // 잠그거나 풀면 앞의 답에서 가리는 이름이 바뀐다. 그때는 처음부터 다시 읽는다.
  // work/read의 누적값과 다른 창이 이미 바꾼 뒤에 구독한 알림의 수는 비교하지 않는다.
  let lockChanges = 0, notifiedLocks = 0, whole = false;
  let uninstall: (() => void) | undefined;
  const listeners = new Set<() => void>();
  const sending = new Set<string>();
  // Other windows may confirm a row while this window is waiting for its
  // own RPC. Retain a copy until this reader sees the matching line too.
  const tracked = new Map<string, Pending>();
  let retry: ReturnType<typeof setTimeout> | undefined;
  let retries = 0, catalogRetries = 0;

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

  // The previous connection may still be finishing its RPC. Read once more
  // when it releases its lock, even if a lost write produced no notification.
  const waiting = new Set<string>();
  function readAfterWrite(name: string) {
    if (waiting.has(name)) return;
    waiting.add(name);
    void navigator.locks.request(name, { mode: "shared" }, () => undefined).then(() => {
      waiting.delete(name);
      if (!disposed) void refresh();
    }, () => waiting.delete(name));
  }

  // A read that started before a write, or has a notification queued behind it,
  // cannot authorize replacing that write. Keep the old row until the button is pressed.
  async function resendOffers(before: Pending[], next: ReadResult) {
    const offers: Record<string, Resend> = {};
    if (!before.length) return offers;
    const held = (await globalThis.navigator?.locks?.query())?.held ?? [];
    const outstanding = readJournal(storage).rows;
    for (const row of before) {
      if (!outstanding.some(item => item.id === row.id)) continue;
      if (held.some(lock => lock.name === writeLock(row.key))) {
        readAfterWrite(writeLock(row.key));
        continue;
      }
      if (row.key === "say") {
        offers.say = { id: row.id, submitted: draft.submitted?.id === row.id ? draft.submitted : undefined };
        continue;
      }
      const [workId, questionId] = JSON.parse(row.key) as [string, string];
      const question = next.works.find(view => view.work.id === workId)?.work.questions.find(q => q.id === questionId);
      if (!question) continue;
      const matches: string[] = [];
      for (const option of question.options) {
        if (await fingerprint(option.label, workId) === row.fingerprint) matches.push(option.id);
      }
      offers[row.key] = { id: row.id, optionId: matches.length === 1 ? matches[0] : undefined };
    }
    return offers;
  }

  // 새 목록을 기다리는 동안 앞의 답과 한 장, 선택지, 이름을 표시하지 않는다.
  // 사용자가 직접 한 말과 보내지 않은 글은 보존한다.
  function invalidate(seen: number) {
    lockChanges = seen;
    whole = true;
    if (snapshot.projects === undefined) {
      // 한 저장소 화면에서도 답변 본문에 지난 대화의 인용이 있다. 다시 읽기에 실패해도 옛 원문이 남지 않는다.
      const said = snapshot.said.filter(line => line.who === "me" || !line.readPieces?.length);
      if (said.length !== snapshot.said.length) {
        snapshot = { ...snapshot, said };
        listeners.forEach(listener => listener());
      }
      return;
    }
    snapshot = {
      ...snapshot, deliveryProofs: undefined, projects: [], parts: [], works: [], others: { count: 0, working: 0 }, lockChanges,
      said: snapshot.said.filter(line => line.who === "me").map(line => ({
        ...line, workspace: null, projectCandidates: undefined, readPieces: undefined,
      })),
    };
    if (isCurrent()) useAkraSurface.setState({ resends: {} });
    listeners.forEach(listener => listener());
  }

  async function refresh() {
    dirty = true;
    if (reading || disposed) return;
    reading = true;
    try {
      while (dirty && !disposed) {
        dirty = false;
        clearTimeout(retry);
        const before = readJournal(storage).rows.filter(row => !sending.has(row.id));
        if (isCurrent() && Object.keys(useAkraSurface.getState().resends).length) useAkraSurface.setState({ resends: {} });
        const all = whole;
        const cursor = all ? 0 : after();
        const started = notifiedLocks;
        whole = false;
        const delta = await client.requestBounded<ReadResult>(methods.read, { after: cursor }, waitMs)
          .catch((error: unknown) => { whole ||= all; throw error; });
        if (disposed) return;
        if (started !== notifiedLocks) continue;
        if (delta.lockChanges !== undefined && delta.lockChanges < lockChanges) {
          whole = true;
          throw new Error("Stale project snapshot");
        }
        // 알림보다 읽기 답이 앞설 수도 있다. 잠금이 달라진 증분을 옛 말에 붙이지 않는다.
        if (delta.lockChanges !== undefined) context.observeLocks(delta.lockChanges);
        const unreadable = delta.projects?.some(project => project.reason === "unreadable");
        if (cursor && (unreadable || delta.lockChanges !== undefined && delta.lockChanges > lockChanges ||
            (snapshot.projects === undefined) !== (delta.projects === undefined))) {
          invalidate(delta.lockChanges ?? lockChanges);
          dirty = true;
          continue;
        }
        const next = combine(cursor ? snapshot : { works: [], said: [] }, delta);
        lockChanges = next.lockChanges ?? lockChanges;
        await reconcile(next);
        if (disposed) return;
        if (started !== notifiedLocks) continue;
        const offers = await resendOffers(dirty ? [] : before, next);
        if (disposed) return;
        if (started !== notifiedLocks) continue;
        snapshot = next;
        retries = 0;
        // 목록을 다시 읽으면 이전 답의 가림도 바뀐다. 자동 재시도는 두 번만 한다.
        whole = !!unreadable;
        if (!unreadable) catalogRetries = 0;
        else if (!dirty && catalogRetries < 2) retry = setTimeout(() => void refresh(), 250 * ++catalogRetries);
        const resends = dirty ? {} : offers;
        const locks = readJournal(storage).rows;
        if (!uninstall) {
          uninstall = installAkraSurface(source, {
            draft: draft.text, savedDraft: draft.savedDraft ?? "", draftRevision: draft.revision, resends,
            sendFailed: locks.some(row => row.key === "say") ? "unknown" : null,
            answers: Object.fromEntries(locks.filter(row => row.key !== "say").map(row => [row.key, "unknown" as const])),
          }, draft);
        } else if (isCurrent()) {
          useAkraSurface.setState(state => ({
            resends,
            sendFailed: state.sendFailed === "unknown" && !locks.some(row => row.key === "say") ? null : state.sendFailed,
            answers: Object.fromEntries(Object.entries(state.answers).filter(([key, status]) =>
              status !== "unknown" || locks.some(row => row.key === key))),
          }));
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

  function currentChoice(params: AnswerParams) {
    const work = snapshot.works.find(view => view.work.id === params.workId)?.work;
    return work?.questions.find(q => q.id === params.questionId)?.options.find(option => option.id === params.optionId);
  }

  async function dispatch(key: string, params: SayParams | AnswerParams, text: string, scope: string | null, revision: number | null, resendId?: string) {
    let row: Pending;
    try {
      row = { key, after: after(), id: crypto.randomUUID(), fingerprint: await fingerprint(text, scope) };
      await update(storage, state => {
        if (!isCurrent()) throw new AkraWriteNotSent();
        const other = state.rows.find(item => item.key === key);
        if (other?.id !== resendId || (resendId && useAkraSurface.getState().resends[key]?.id !== resendId)) {
          if (other) tracked.set(other.id, other);
          throw new UnconfirmedWrite();
        }
        // The options can change while fingerprinting or waiting for the journal.
        if (resendId && "optionId" in params && currentChoice(params)?.label !== text) throw new UnconfirmedWrite();
        if (other) state.rows = state.rows.filter(item => item.id !== other.id);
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
    if (resendId) tracked.delete(resendId);
    tracked.set(row.id, row);
    sending.add(row.id);
    if ("text" in params) draft.submitted = { id: row.id, revision, params };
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
    }
  }

  async function write(key: string, params: SayParams | AnswerParams, text: string, scope: string | null, resendId?: string) {
    // A reconnect in another window must not replace a still-running RPC.
    // A picked project did not come from the input, so no input revision matches it and the draft stays.
    const revision = resendId && draft.submitted?.id === resendId ? draft.submitted.revision
      : "projectId" in params ? null : useAkraSurface.getState().draftRevision;
    const send = () => dispatch(key, params, text, scope, revision, resendId);
    try {
      if (!globalThis.navigator?.locks) return await send();
      await navigator.locks.request(writeLock(key), { ifAvailable: true }, async lock => {
        if (!lock) throw new UnconfirmedWrite();
        return send();
      });
    } finally {
      // Reconcile late notifications and lost acknowledgements. Never repeat a write.
      if (!disposed) void refresh();
    }
  }

  // 조각은 (발화, 순서, 판)으로 멱등이다. 기록 질문은 원래 발화 번호를 돌려주기도 한다.
  // 입력창의 전송 장부와 섞지 않고 매번 Gateway에서 읽은 결과로만 화면을 갱신한다.
  async function assign(params: AssignmentParams) {
    if (!isCurrent() || !currentAssignment(snapshot, params.assignment)) throw new AkraWriteNotSent();
    try {
      const result = await client.requestBounded<SayResult>(methods.say, params, waitMs);
      if (!Number.isSafeInteger(result?.number) || result.number <= 0) throw new Error("Invalid assignment result");
    } finally {
      if (isCurrent()) await refresh();
    }
  }

  const context = connectContext(client, openTalk);
  const source: AkraSurfaceSource = {
    context,
    getSnapshot: () => snapshot,
    subscribe(listener) { listeners.add(listener); return () => listeners.delete(listener); },
    say: (params, resendId) => "assignment" in params ? assign(params) : write("say", params, params.text, params.workspace, resendId),
    async answer(params, resendId) {
      const choice = currentChoice(params);
      if (!choice) throw new AkraWriteNotSent();
      return write(JSON.stringify([params.workId, params.questionId]), params, choice.label, params.workId, resendId);
    },
    async stop(params) {
      const target = snapshot.works.find(view => view.work.id === params.workId)?.work;
      if (!isCurrent() || !target || target.revision !== params.revision ||
          target.stage === "done" || target.stage === "stopped") throw new AkraWriteNotSent();
      // Stopping a revision is idempotent. Never replay a lost request on
      // reconnect or use a newer revision without showing it to the person.
      try {
        const result = await client.requestBounded<StopResult>(methods.stop, params, waitMs);
        if (result.workId !== params.workId) throw new Error("Unknown stop result");
      } finally {
        if (isCurrent()) await refresh();
      }
    },
    async listen() {
      const failureVersion = snapshot.listenFailureVersion;
      if (snapshot.listenFailure?.kind === "unknown") return;
      if (failureVersion === undefined) {
        await client.requestBounded(methods.listen, {}, waitMs);
      } else {
        try { await client.requestBounded(methods.listen, { failureVersion }, waitMs); }
        finally { if (isCurrent()) await refresh(); }
      }
    },
    async openRoom(room) {
      if (!room.dotId || !room.roomId || !isCurrent() || !snapshot.works.some(view => view.dotRoom?.dotId === room.dotId && view.dotRoom.roomId === room.roomId)) throw new Error("Unknown Akra room");
      await open(room);
    },
  };
  const unsubscribe = client.onNotification((method, params) => {
    const seen = method === PROJECT_CHANGED ? (params as Partial<ProjectChanged> | undefined)?.lockChanges : undefined;
    if (seen !== undefined && Number.isSafeInteger(seen) && seen > notifiedLocks) {
      notifiedLocks = seen;
      invalidate(lockChanges);
      void refresh();
    } else if (method === AKRA_WORK_CHANGED) void refresh();
  });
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
      draft.savedDraft = state.savedDraft;
      draft.revision = state.draftRevision;
    }
    disposed = true;
    unsubscribe();
    context.dispose();
    uninstall?.();
    listeners.clear();
  }
  void refresh();
  return dispose;
}
