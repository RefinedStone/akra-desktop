// 이 Gateway 의 프로젝트 맥락이다 (plan 65 V2). Akra 화면이 부를 때만 읽는다. 꺼져 있거나 맥락을 모르는 Gateway 이면
// `getSnapshot` 이 null 이고, 화면은 맥락이 없던 때와 같다. 아직 모르면 undefined 이다.
import {
  PROJECT_CHANGED, PROJECT_METHODS as methods, type ContextStatus, type DeletePieceParams, type EditPieceParams,
  type Lend, type LendResult, type LendsParams, type ListContextResult, type PinPieceParams, type ProjectChanged,
} from "../../shared/projectContext";
import { JsonRpcError, type JsonRpcClient } from "../rpc/jsonRpcClient";
import type { KnownContext, TalkPlace } from "./contextView";

const WAIT_MS = 25_000;
const AGAIN_MS = 10_000;

export interface ContextSource {
  getSnapshot(): KnownContext;
  subscribe(changed: () => void): () => void;
  /** 부른 뒤에 시작한 읽기가 끝나면 끝난다. 읽지 못하면 앞의 목록에 `stale` 을 달아 남기고, 화면이 듣는 동안 조금 뒤에 다시 읽는다. */
  refresh(): Promise<void>;
  lends(attemptIds: readonly string[]): Promise<readonly Lend[]>;
  /** 고치기, 고정, 지우기는 거절되면 그 오류를 던진다. 끝나기 전에 목록을 다시 읽는다: 거절된 까닭이 목록에 보인다. */
  edit(params: EditPieceParams): Promise<void>;
  pin(params: PinPieceParams): Promise<void>;
  remove(params: DeletePieceParams): Promise<void>;
  /** 원본의 대화를 그 자리에서 연다. 원본이 없으면 거짓이고, 있는지 모르면 던진다. */
  openTalk(place: TalkPlace): Promise<boolean>;
}

export function connectContext(client: Pick<JsonRpcClient, "requestBounded" | "onNotification">, openTalk: ContextSource["openTalk"]): ContextSource & { observeLocks(seen: number): void; dispose(): void } {
  let snapshot: KnownContext;
  let stopped = false, dirty = false;
  /** 이름을 가려야 할 수도 있는 알림의 수이다. */
  let changes = 0;
  // work/read는 Gateway가 켜진 뒤부터, project/changed는 이 접속부터 센다.
  let readLocks = 0, notifiedLocks = 0;
  let reading: Promise<void> | undefined;
  let again: ReturnType<typeof setTimeout> | undefined;
  const listeners = new Set<() => void>();
  const request = <T>(method: string, params: object) => client.requestBounded<T>(method, params, WAIT_MS);

  function publish(next: KnownContext): void {
    if (stopped || next === snapshot) return;
    snapshot = next;
    listeners.forEach((listener) => listener());
  }
  /** 앞에 읽은 것이 지금도 맞는지 모른다. 그 사이에 켜거나 잠갔을 수 있다. */
  function doubt(): void {
    if (!snapshot?.stale) publish(snapshot ? { ...snapshot, stale: true } : undefined);
  }
  async function read(): Promise<void> {
    while (dirty && !stopped) {
      dirty = false;
      clearTimeout(again);
      const before = changes;
      try {
        const { enabled } = await request<ContextStatus>(methods.status, {});
        const read = enabled ? await request<ListContextResult>(methods.list, {}) : null;
        // 읽는 동안 바뀌었으면 바뀌기 전의 답일 수 있다. 버리고 다시 읽는다.
        if (before === changes) publish(read);
      } catch (error) {
        // 맥락을 모르는 Gateway 이다. 이 접속에서는 다시 묻지 않는다.
        if (error instanceof JsonRpcError && error.code === -32601) {
          publish(null);
          stopped = true;
        } else if (!stopped) {
          doubt();
          again = setTimeout(() => { if (listeners.size > 0) void refresh(); }, AGAIN_MS);
        }
      }
    }
  }
  function refresh(): Promise<void> {
    if (stopped) return Promise.resolve();
    dirty = true;
    return reading ??= read().finally(() => {
      reading = undefined;
      if (dirty) return refresh();
    });
  }
  async function write(method: string, params: object): Promise<void> {
    try { await request(method, params); } finally { await refresh(); }
  }

  // work/read로 잠금 변경을 먼저 알 수도 있다. 진행 중이던 목록의 답은 그때부터 버린다.
  function invalidate(): void {
    changes += 1;
    doubt();
  }
  function observeLocks(seen: number): void {
    if (seen <= readLocks) return;
    readLocks = seen;
    invalidate();
    if (listeners.size > 0 || reading) void refresh();
  }
  const unsubscribe = client.onNotification((method, params) => {
    if (method !== PROJECT_CHANGED) return;
    const seen = (params as Partial<ProjectChanged> | undefined)?.lockChanges;
    if (seen === undefined || seen > notifiedLocks) {
      notifiedLocks = seen ?? notifiedLocks;
      invalidate();
    }
    if (listeners.size > 0 || reading) void refresh();
  });
  return {
    observeLocks,
    getSnapshot: () => snapshot,
    subscribe(listener) { listeners.add(listener); return () => listeners.delete(listener); },
    refresh,
    lends: async (attemptIds) => (await request<LendResult>(methods.lends, { attemptIds } satisfies LendsParams)).lends,
    edit: (params) => write(methods.editPiece, params),
    pin: (params) => write(methods.pinPiece, params),
    remove: (params) => write(methods.deletePiece, params),
    openTalk,
    dispose() { stopped = true; clearTimeout(again); unsubscribe(); listeners.clear(); },
  };
}
