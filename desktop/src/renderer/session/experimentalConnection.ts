// 실험 API 를 켠 둘째 Gateway 접속이다. 창의 접속은 안정 API 를 유지한다 (plan 17 D-16). 실험 API 에만 있는 것에 쓴다:
// 대화 내용 찾기(`thread/search`, plan 26 N2), 그림 없이 기록 읽기(`turnPages.ts`), 읽음과 읽지 않음 적기(`markSeen`, `markUnread`). 턴은 보내지 않는다.
import type { RemoteHostBridge } from "../../shared/bridge";
import { t } from "../../shared/i18n";
import type { ThreadSearchResult } from "../../shared/protocol/generated/v2/ThreadSearchResult";
import { JsonRpcClient, NO_RESPONSE } from "../rpc/jsonRpcClient";
import { initializeParams } from "./sessionHandshake";

const HOST = "local";
const SEARCH_LIMIT = 20;
const SEARCH_TIMEOUT_MS = 15_000;
const READY_TIMEOUT_MS = 3_000;

export interface ExperimentalConnection {
  /** 접속이 준비됐는지이다. 3초를 넘기면 거짓이다. */
  ready(): Promise<boolean>;
  request<T>(method: string, params: unknown): Promise<T>;
  /** 로컬 스레드의 내 글과 답에서 찾는다. 최근 순서로 20개까지이다. 찾지 못하는 상태이면 거절한다. */
  search(searchTerm: string): Promise<ThreadSearchResult[]>;
}

function deferred() {
  let resolve!: () => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<void>((accept, refuse) => { resolve = accept; reject = refuse; });
  promise.catch(() => undefined);
  return { promise, resolve, reject };
}

export function within<T>(timeoutMs: number, work: Promise<T>, what: string): Promise<T> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`${what}: timeout`)), timeoutMs);
    work.then(resolve, reject).finally(() => clearTimeout(timer));
  });
}

export function openExperimentalConnection(remote: RemoteHostBridge, clientVersion: string): ExperimentalConnection {
  const client = new JsonRpcClient((text) => remote.send(HOST, text));
  // 이 접속은 승인 요청에 답하지 않는다. 답은 창의 접속이 한다.
  client.setServerRequestHandler(async () => NO_RESPONSE);
  let connection = deferred();
  remote.onMessage((host, text) => { if (host === HOST) client.handleText(text); });
  remote.onConnectionState((host, state) => {
    if (host !== HOST) return;
    if (state.phase === "disconnected") {
      // 끊긴 접속은 main 이 다시 연다. 그 사이의 요청만 실패한다.
      const reason = state.detail ?? t("session.gatewayClosed");
      client.reset(reason);
      connection.reject(new Error(reason));
      connection = deferred();
      return;
    }
    if (state.phase !== "connected") return;
    const { resolve, reject } = connection;
    const { capabilities, ...params } = initializeParams(clientVersion);
    client.request("initialize", { ...params, capabilities: { ...capabilities, experimentalApi: true } })
      .then(() => { client.notify("initialized"); resolve(); }, reject);
  });
  remote.open(HOST);
  return {
    ready: () => within(READY_TIMEOUT_MS, connection.promise, "initialize").then(() => true, () => false),
    request: (method, params) => client.request(method, params),
    // 접속을 기다리는 시간도 센다. initialize 에 답하지 않는 Codex 는 "찾는 중"으로 남지 않는다.
    search: (searchTerm) => within(SEARCH_TIMEOUT_MS, connection.promise
      .then(() => client.requestBounded<{ data: ThreadSearchResult[] }>("thread/search", { searchTerm, limit: SEARCH_LIMIT, sortKey: "recency_at" }, SEARCH_TIMEOUT_MS))
      .then(({ data }) => data), "thread/search"),
  };
}

let shared: ExperimentalConnection | undefined;

/** 창에 하나이다. main 은 한 창에 `local` 접속을 하나만 둔다. 처음 쓸 때 열고 창이 닫힐 때까지 둔다. */
export function experimentalConnection(remote: RemoteHostBridge, clientVersion: string): ExperimentalConnection {
  return shared ??= openExperimentalConnection(remote, clientVersion);
}
