// 사용자가 누르면 Gateway 를 끄고 새로 띄운다. 일하는 중이거나 다른 프로그램이 붙은 Gateway 는 스스로 거절한다. 강제로 끄지 않는다.
import { connect } from "node:net";

import WebSocket from "ws";

import type { GatewayRestart } from "../shared/bridge";

/** `crates/platform/src/gateway_endpoint.rs` 의 `STOP_PATH`, `STOP_REQUEST` 이다. Gateway 는 글자까지 비교한다. */
const STOP_URL = "ws://localhost/host/akra-lifecycle";
const STOP_REQUEST = '{"jsonrpc":"2.0","id":1,"method":"akra/gateway/stop","params":{}}';
const STOP_WAIT_MS = 10_000;
/** 닫은 접속과 그 접속의 마지막 일을 Gateway 가 정리하는 데 잠깐 걸린다. 그동안의 거절은 다시 묻는다. */
const STOP_TRIES = 6;
const STOP_RETRY_MS = 500;

/** Gateway 가 끝나겠다고 답하면 true, 거절하면 false 이다. 떠 있지 않으면 끈 것과 같다. */
export function requestGatewayStop(endpoint: string): Promise<boolean> {
  return new Promise((accept, reject) => {
    const socket = new WebSocket(STOP_URL, { createConnection: () => connect(endpoint), perMessageDeflate: false, handshakeTimeout: STOP_WAIT_MS });
    const timer = setTimeout(() => socket.terminate(), STOP_WAIT_MS);
    socket.on("open", () => socket.send(STOP_REQUEST));
    socket.on("message", data => {
      const stopped = (JSON.parse(data.toString()) as { result?: { stopped?: unknown } }).result?.stopped;
      if (typeof stopped === "boolean") accept(stopped);
      socket.close();
    });
    socket.on("error", (error: NodeJS.ErrnoException) => {
      if (error.code === "ENOENT" || error.code === "ECONNREFUSED") accept(true);
      else reject(error);
    });
    socket.on("close", () => {
      clearTimeout(timer);
      reject(new Error("Gateway 가 끝났는지 확인하지 못했습니다."));
    });
  });
}

/** 이 앱의 접속을 모두 쉬게 한 뒤 끈다. 결과와 관계없이 다시 붙고, 붙을 Gateway 가 없으면 접속이 새로 띄운다. */
export async function restartGateway(
  endpoint: string,
  sessions: readonly { pause(): () => void }[],
  stop: (endpoint: string) => Promise<boolean> = requestGatewayStop,
  retryMs = STOP_RETRY_MS,
): Promise<GatewayRestart> {
  const resume = sessions.map(session => session.pause());
  try {
    for (let left = STOP_TRIES; left > 0; left -= 1) {
      if (await stop(endpoint)) return "restarted";
      if (left > 1) await new Promise(done => setTimeout(done, retryMs));
    }
    return "busy";
  } finally {
    for (const again of resume) again();
  }
}
