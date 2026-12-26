// 대화 내용 찾기이다 (plan 26 N2). Codex 의 `thread/search` 는 실험 API 를 켠 접속에서만 답한다. 창의 접속에서 켜면 승인
// 요청 같은 다른 메시지의 모양도 바뀔 수 있으므로, 명령 창에서 찾는 동안에만 둘째 접속을 연다. 턴은 보내지 않는다.
import type { RemoteHostBridge } from "../../shared/bridge";
import type { ThreadSearchResult } from "../../shared/protocol/generated/v2/ThreadSearchResult";
import { JsonRpcClient, NO_RESPONSE } from "../rpc/jsonRpcClient";
import { initializeParams } from "./sessionHandshake";

const HOST = "local";
const SEARCH_LIMIT = 20;
const SEARCH_TIMEOUT_MS = 15_000;

export interface ConversationSearch {
  /** 로컬 스레드의 내 글과 답에서 찾는다. 최근 순서로 20개까지이다. 찾지 못하는 상태이면 거절한다. */
  search(searchTerm: string): Promise<ThreadSearchResult[]>;
  close(): void;
}

function deferred() {
  let resolve!: () => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<void>((accept, refuse) => { resolve = accept; reject = refuse; });
  promise.catch(() => undefined);
  return { promise, resolve, reject };
}

export function openConversationSearch(remote: RemoteHostBridge, clientVersion: string): ConversationSearch {
  const client = new JsonRpcClient((text) => remote.send(HOST, text));
  // 이 접속은 승인 요청에 답하지 않는다. 답은 창의 접속이 한다.
  client.setServerRequestHandler(async () => NO_RESPONSE);
  let connection = deferred();
  // 끊긴 접속은 main 이 다시 연다. 그 사이의 찾기만 실패한다.
  const lost = (reason: string) => {
    client.reset(reason);
    connection.reject(new Error(reason));
    connection = deferred();
  };
  const stops = [
    remote.onMessage((host, text) => { if (host === HOST) client.handleText(text); }),
    remote.onConnectionState((host, state) => {
      if (host !== HOST) return;
      if (state.phase === "disconnected") return lost(state.detail ?? "Gateway 접속이 끊겼습니다.");
      if (state.phase !== "connected") return;
      const { resolve, reject } = connection;
      const { capabilities, ...params } = initializeParams(clientVersion);
      client.request("initialize", { ...params, capabilities: { ...capabilities, experimentalApi: true } })
        .then(() => { client.notify("initialized"); resolve(); }, reject);
    }),
  ];
  remote.open(HOST);
  return {
    search(searchTerm) {
      // 접속을 기다리는 시간도 센다. initialize 에 답하지 않는 Codex 는 "찾는 중"으로 남지 않는다.
      return new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error("thread/search: timeout")), SEARCH_TIMEOUT_MS);
        connection.promise
          .then(() => client.requestBounded<{ data: ThreadSearchResult[] }>("thread/search", { searchTerm, limit: SEARCH_LIMIT, sortKey: "updated_at" }, SEARCH_TIMEOUT_MS))
          .then(({ data }) => resolve(data), reject)
          .finally(() => clearTimeout(timer));
      });
    },
    close() {
      for (const stop of stops) stop();
      lost("closed");
      remote.close(HOST);
    },
  };
}
