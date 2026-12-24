// 대화 내용 찾기이다 (plan 26 N2). Codex 의 `thread/search` 는 실험 API 를 켠 접속에서만 답한다. 창의 접속에서 켜면 승인
// 요청 같은 다른 메시지의 모양도 바뀔 수 있으므로, 찾을 때만 접속을 따로 열고 답을 받으면 닫는다. 턴은 보내지 않는다.
import type { InitializeParams } from "../shared/protocol/generated/InitializeParams";
import type { ThreadSearchResult } from "../shared/protocol/generated/v2/ThreadSearchResult";
import { openGatewaySocket } from "./gatewayConnection";

const SEARCH_LIMIT = 20;
const SEARCH_TIMEOUT_MS = 15_000;

export function searchThreads(endpoint: string, searchTerm: string, clientVersion: string, timeoutMs = SEARCH_TIMEOUT_MS): Promise<ThreadSearchResult[]> {
  const initialize: InitializeParams = {
    clientInfo: { name: "akra-desktop-search", title: "Akra Desktop", version: clientVersion },
    capabilities: { experimentalApi: true, requestAttestation: false, optOutNotificationMethods: [] },
  };
  return new Promise((resolve, reject) => {
    const socket = openGatewaySocket(endpoint);
    const send = (message: object) => socket.send(JSON.stringify({ jsonrpc: "2.0", ...message }));
    const fail = (reason: string) => {
      clearTimeout(timer);
      socket.close();
      reject(new Error(reason));
    };
    const timer = setTimeout(() => fail("대화 내용을 찾는 시간이 초과되었습니다."), timeoutMs);
    socket.on("open", () => send({ id: 1, method: "initialize", params: initialize }));
    socket.on("message", (data) => {
      let message: { id?: unknown; result?: { data?: ThreadSearchResult[] }; error?: { message?: string } };
      try {
        message = JSON.parse(data.toString()) as typeof message;
      } catch {
        return fail("대화 내용 찾기의 답을 읽을 수 없습니다.");
      }
      if (message.id !== 1 && message.id !== 2) return;
      if (message.error) return fail(message.error.message ?? "대화 내용을 찾지 못했습니다.");
      if (message.id === 1) {
        send({ method: "initialized" });
        send({ id: 2, method: "thread/search", params: { searchTerm, limit: SEARCH_LIMIT, sortKey: "updated_at" } });
        return;
      }
      clearTimeout(timer);
      socket.close();
      resolve(message.result?.data ?? []);
    });
    socket.on("error", (error) => fail(error.message));
    socket.on("close", () => fail("Gateway 접속이 닫혔습니다."));
  });
}
