// renderer 의 JSON-RPC 클라이언트이다. 요청 ID, 대기 중 요청, 알림 처리기, 서버 요청 처리기를 가진다.
// 전송은 메시지 버스(문자열)에 맡긴다. 연결이 다시 맺어지면 `reset` 으로 대기 중 요청을 오류로 끝낸다.
import { t } from "../../shared/i18n";
import { hostText } from "../session/hostText";

export type JsonRpcId = number | string;

const JSON_RPC_METHOD_NOT_FOUND = -32601;
const JSON_RPC_INTERNAL_ERROR = -32603;

/** 요청을 보내지 않았다는 뜻이다. 보내기의 결과를 아는 데 쓰므로 모든 곳이 이 값을 쓴다. */
export const GATEWAY_OFFLINE = t("rpc.offline");

export class JsonRpcError extends Error {
  constructor(
    readonly code: number,
    message: string,
    readonly data?: unknown,
  ) {
    super(message);
    this.name = "JsonRpcError";
  }
}

// Generic server/internal errors do not prove that a non-idempotent request
// had no side effect. Only protocol-level pre-execution refusals are definitive.
export function isDefiniteRejection(error: unknown): error is JsonRpcError {
  return error instanceof JsonRpcError && [-32700, -32600, -32601, -32602].includes(error.code);
}

/** 이 글은 화면에 그대로 나올 수 있다. 괄호 안은 문제를 찾을 때 쓴다. */
const NO_ANSWER = t("rpc.noAnswer"), LATE_ANSWER = t("rpc.lateAnswer");

interface PendingRequest {
  method: string;
  resolve(value: unknown): void;
  reject(error: Error): void;
}

export type NotificationListener = (method: string, params: unknown) => void;

/** 처리기가 이 값을 돌려주면 응답을 보내지 않는다. 다른 창이 이미 답해서 요청이 닫혔을 때 쓴다 (Q-03). */
export const NO_RESPONSE: unique symbol = Symbol("no-response");

export type ServerRequestHandler = (
  method: string,
  params: unknown,
  id: JsonRpcId,
) => Promise<unknown | typeof NO_RESPONSE>;

interface IncomingMessage {
  id?: JsonRpcId | null;
  method?: string;
  params?: unknown;
  result?: unknown;
  error?: { code: number; message: string; data?: unknown };
}

export class JsonRpcClient {
  private nextId = 1;
  private readonly pending = new Map<JsonRpcId, PendingRequest>();
  private readonly notificationListeners = new Set<NotificationListener>();
  private serverRequestHandler: ServerRequestHandler | undefined;

  constructor(private readonly sendText: (text: string) => void) {}

  request<T>(method: string, params?: unknown, beforeSend?: (id: number) => void): Promise<T> {
    return this.startRequest(method, params, beforeSend);
  }

  /** Read-only callers may bound their own wait; ordinary turn requests retain their lifetime. */
  requestBounded<T>(method: string, params: unknown, timeoutMs: number, signal?: AbortSignal): Promise<T> {
    return this.startRequest(method, params, undefined, { timeoutMs, signal });
  }

  private startRequest<T>(method: string, params?: unknown, beforeSend?: (id: number) => void,
    bounded?: { timeoutMs: number; signal?: AbortSignal }): Promise<T> {
    const id = this.nextId++;
    return new Promise<T>((resolve, reject) => {
      const signal = bounded?.signal;
      if (signal?.aborted) { reject(new Error(method + ": cancelled")); return; }
      beforeSend?.(id);
      let timer: ReturnType<typeof setTimeout> | undefined;
      const cleanup = () => {
        if (timer !== undefined) clearTimeout(timer);
        signal?.removeEventListener("abort", abort);
      };
      const cancel = (reason: string) => {
        if (!this.pending.delete(id)) return;
        cleanup();
        reject(new Error(reason));
      };
      const abort = () => cancel(method + ": cancelled");
      this.pending.set(id, {
        method,
        resolve: value => { cleanup(); resolve(value as T); },
        reject: error => { cleanup(); reject(error); },
      });
      if (bounded) {
        timer = setTimeout(() => cancel(`${LATE_ANSWER} (${method}: timed out)`), bounded.timeoutMs);
        signal?.addEventListener("abort", abort, { once: true });
        if (signal?.aborted) { abort(); return; }
      }
      try {
        this.sendText(JSON.stringify({ jsonrpc: "2.0", id, method, params }));
      } catch (error) {
        this.pending.delete(id);
        cleanup();
        reject(error);
      }
    });
  }

  notify(method: string, params?: unknown): void {
    this.sendText(JSON.stringify({ jsonrpc: "2.0", method, params }));
  }

  onNotification(listener: NotificationListener): () => void {
    this.notificationListeners.add(listener);
    return () => this.notificationListeners.delete(listener);
  }

  /** 서버가 보낸 요청(승인 등)에 답할 처리기이다. 없으면 method not found 로 답한다. */
  setServerRequestHandler(handler: ServerRequestHandler | undefined): void {
    this.serverRequestHandler = handler;
  }

  /** 연결이 끊기거나 다시 맺어졌을 때 대기 중 요청을 모두 오류로 끝낸다. */
  reset(reason: string): void {
    const pending = [...this.pending.values()];
    this.pending.clear();
    for (const request of pending) {
      request.reject(new Error(`${NO_ANSWER} (${request.method}: ${reason})`));
    }
  }

  get pendingCount(): number {
    return this.pending.size;
  }

  handleText(text: string): void {
    let message: IncomingMessage;
    try {
      message = JSON.parse(text) as IncomingMessage;
    } catch {
      return;
    }
    const hasId = message.id !== undefined && message.id !== null;
    if (message.method && hasId) {
      void this.answerServerRequest(message.id as JsonRpcId, message.method, message.params);
    } else if (message.method) {
      for (const listener of this.notificationListeners) {
        listener(message.method, message.params);
      }
    } else if (hasId) {
      this.settle(message.id as JsonRpcId, message);
    }
  }

  private settle(id: JsonRpcId, message: IncomingMessage): void {
    const request = this.pending.get(id);
    if (!request) {
      return;
    }
    this.pending.delete(id);
    if (message.error) {
      const { code, message: sent, data } = message.error;
      request.reject(new JsonRpcError(code, hostText(sent, (data as { hostText?: unknown } | null | undefined)?.hostText), data));
    } else {
      request.resolve(message.result);
    }
  }

  private async answerServerRequest(id: JsonRpcId, method: string, params: unknown): Promise<void> {
    if (!this.serverRequestHandler) {
      this.sendError(id, JSON_RPC_METHOD_NOT_FOUND, `unsupported server request: ${method}`);
      return;
    }
    try {
      const result = await this.serverRequestHandler(method, params, id);
      if (result !== NO_RESPONSE) {
        this.sendText(JSON.stringify({ jsonrpc: "2.0", id, result }));
      }
    } catch (error) {
      const code = error instanceof JsonRpcError ? error.code : JSON_RPC_INTERNAL_ERROR;
      this.sendError(id, code, error instanceof Error ? error.message : String(error));
    }
  }

  private sendError(id: JsonRpcId, code: number, message: string): void {
    this.sendText(JSON.stringify({ jsonrpc: "2.0", id, error: { code, message } }));
  }
}
