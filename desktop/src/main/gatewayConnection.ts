// 창 하나의 Gateway 접속이다 (04 §4: 창마다 접속 1개). 메시지는 해석하지 않고 문자열 그대로 주고받는다.
// 접속이 끊기면 1초에서 시작해 최대 30초 간격으로 다시 접속한다. 접속에 실패하면 데몬을 한 번 시작한다.
// electron 에 의존하지 않으므로 Node 에서 바로 시험할 수 있다.
import { connect } from "node:net";

import WebSocket from "ws";

import type { ConnectionState } from "../shared/bridge";

const RECONNECT_INITIAL_MS = 1_000;
const RECONNECT_MAX_MS = 30_000;
/** 데몬 시작을 너무 자주 시도하지 않도록 한 번 시도한 뒤 이 시간 동안은 다시 시도하지 않는다. */
const DAEMON_START_COOLDOWN_MS = 10_000;
/** Gateway 의 한도와 같다. 긴 스레드의 `thread/resume` 응답은 ws 기본값(100 MiB)을 넘을 수 있다. */
const MAX_MESSAGE_BYTES = 256 * 1024 * 1024;
/**
 * Gateway 는 모르는 호스트의 접속과, 클라우드가 로그인을 거절한 접속을 이 코드로 닫는다 (plan 25 §3.1, §7).
 * 다시 접속해도 같으므로 다시 접속하지 않는다.
 */
const CLOSE_UNKNOWN_HOST = 1008;
/** Gateway 는 떠 있으나 Codex 를 실행하지 못했다 (`session.rs` 의 `CloseCode::Again`). */
const CLOSE_CODEX_UNAVAILABLE = 1013;
/** Gateway 는 앱이 띄우는 데 몇 초가 걸린다. 이만큼 이어서 붙지 못했을 때만 까닭으로 알린다. */
const UNREACHABLE_ATTEMPTS = 3;
/** 클라우드 다리(`cloud_upstream.rs`)가 로그인 거절에 쓰는 close 이유이다. */
const LOGIN_REJECTED_REASON = "cloud login rejected";

export interface GatewayConnectionOptions {
  endpoint: string;
  /** Gateway 가 중계할 app-server 호스트이다 (plan 25). 없으면 `local` 이다. */
  host?: string;
  /** Only the local Web Host owner supplies both control mode and its launcher. */
  localControl?: boolean;
  onMessage(text: string): void;
  onState(state: ConnectionState): void;
  /** 접속이 실패했을 때 데몬을 시작한다. 없으면 시작하지 않는다. */
  startDaemon?: () => void;
  reconnectInitialMs?: number;
  reconnectMaxMs?: number;
  now?: () => number;
}

export function nextReconnectDelay(currentMs: number, maxMs = RECONNECT_MAX_MS): number {
  return Math.min(currentMs * 2, maxMs);
}

type GatewaySocket = Pick<WebSocket, "close" | "send" | "readyState"> & {
  on(event: "open", listener: () => void): void;
  on(event: "message", listener: (data: WebSocket.RawData, binary: boolean) => void): void;
  on(event: "error", listener: (error: NodeJS.ErrnoException) => void): void;
  on(event: "close", listener: (code: number, reason: Buffer) => void): void;
};
type OpenSocket = (endpoint: string, host?: string) => GatewaySocket;

export function openGatewaySocket(endpoint: string, host?: string): GatewaySocket {
  // The URL names the route; the physical transport is the unix socket or named pipe.
  const url = host ? "ws://localhost/host/" + encodeURIComponent(host) : "ws://localhost/";
  return new WebSocket(url, {
    createConnection: () => connect(endpoint),
    perMessageDeflate: false,
    maxPayload: MAX_MESSAGE_BYTES,
  });
}

export class GatewayConnection {
  private socket: GatewaySocket | undefined;
  private retryTimer: NodeJS.Timeout | undefined;
  private retryDelayMs: number;
  /** 소켓이 열리지 않은 채 이어서 실패한 횟수이다. */
  private unreachable = 0;
  private lastDaemonStartAt = Number.NEGATIVE_INFINITY;
  private closed = false;
  private started = false;

  constructor(
    private readonly options: GatewayConnectionOptions,
    private readonly openSocket: OpenSocket = openGatewaySocket,
  ) {
    this.retryDelayMs = options.reconnectInitialMs ?? RECONNECT_INITIAL_MS;
  }

  start(): void {
    if (this.started || this.closed) return;
    this.started = true;
    this.connect();
  }

  /** 연결되어 있지 않으면 메시지를 버린다. renderer 는 연결 상태를 보고 다시 보낸다. */
  send(text: string): boolean {
    if (this.socket?.readyState !== WebSocket.OPEN) {
      return false;
    }
    this.socket.send(text);
    return true;
  }

  close(): void {
    if (this.closed) return;
    this.closed = true;
    clearTimeout(this.retryTimer);
    this.retryTimer = undefined;
    const socket = this.socket;
    this.socket = undefined;
    socket?.close();
  }

  private connect(): void {
    if (this.closed) {
      return;
    }
    const { endpoint, host } = this.options;
    this.options.onState({ phase: "connecting", endpoint });
    if (this.closed) return;
    const socket = this.openSocket(endpoint, host);
    this.socket = socket;
    const isCurrent = () => this.socket === socket && !this.closed;
    let opened = false;
    let failure: string | undefined;

    socket.on("open", () => {
      if (!isCurrent()) return;
      opened = true;
      this.unreachable = 0;
      this.options.onState({ phase: "connected", endpoint });
    });
    socket.on("message", (data, isBinary) => {
      if (isCurrent() && !isBinary) {
        // 붙자마자 닫는 Gateway 에 1초마다 다시 붙지 않게, 답을 받은 접속만 간격을 처음으로 돌린다.
        this.retryDelayMs = this.options.reconnectInitialMs ?? RECONNECT_INITIAL_MS;
        this.options.onMessage(data.toString());
      }
    });
    socket.on("error", (error: NodeJS.ErrnoException) => {
      if (isCurrent()) failure = error.code ?? error.message;
    });
    socket.on("close", (code, reason) => {
      // A stale or deliberately retired socket cannot change state, launch a daemon, or retry.
      if (!isCurrent()) return;
      this.socket = undefined;
      if (code === CLOSE_UNKNOWN_HOST) {
        const detail =
          reason.toString() === LOGIN_REJECTED_REASON
            ? "클라우드가 로그인을 거절했습니다. codex 로 다시 로그인한 뒤 클라우드 에이전트를 껐다 켜세요."
            : `Gateway 에 호스트 ${host ?? "local"} 가 없습니다.`;
        this.options.onState({ phase: "disconnected", endpoint, detail });
        return;
      }
      if (!opened) {
        this.unreachable += 1;
        this.maybeStartDaemon();
      }
      this.scheduleReconnect(opened ? `closed ${code}` : failure,
        code === CLOSE_CODEX_UNAVAILABLE ? "codex" : this.unreachable >= UNREACHABLE_ATTEMPTS ? "gateway" : undefined);
    });
  }

  private maybeStartDaemon(): void {
    const now = this.options.now?.() ?? Date.now();
    const { host, localControl } = this.options;
    const ownerControl = host === "akra-control" && localControl === true;
    if ((host && !ownerControl) || !this.options.startDaemon || now - this.lastDaemonStartAt < DAEMON_START_COOLDOWN_MS) {
      return;
    }
    this.lastDaemonStartAt = now;
    this.options.startDaemon();
  }

  private scheduleReconnect(detail: string | undefined, cause: ConnectionState["cause"]): void {
    if (this.closed) {
      return;
    }
    const delay = this.retryDelayMs;
    this.options.onState({
      phase: "disconnected",
      endpoint: this.options.endpoint,
      retryInMs: delay,
      ...(detail ? { detail } : {}),
      ...(cause ? { cause } : {}),
    });
    if (this.closed) return;
    this.retryDelayMs = nextReconnectDelay(delay, this.options.reconnectMaxMs ?? RECONNECT_MAX_MS);
    this.retryTimer = setTimeout(() => {
      this.retryTimer = undefined;
      this.connect();
    }, delay);
  }
}
