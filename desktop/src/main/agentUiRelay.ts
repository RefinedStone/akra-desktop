// main 이 창(renderer)에 UI 도구 호출을 보내고 답을 받는다 (plan 36 §5.1). 답은 호출을 받은 창만 보낼 수 있다.
import { randomUUID } from "node:crypto";
import type { UiCallAnswer, UiCallRequest, UiToolStatus } from "../shared/agentUi";

/** `ui_wait` 만 10초까지 기다리고 나머지 `ui_*` 는 바로 답한다. 창이 이 시간 안에 답하지 않으면 실패로 돌려준다. */
export const UI_CALL_DEADLINE_MS = 12_000;
/**
 * 모든 상태를 적어야 컴파일된다. 빠진 상태의 답은 아래에서 `denied` 로 바뀌기 때문이다. `budget_exhausted` 는 main 만 낸다
 * (plan 36 §5.6). 창이 내면 `denied` 이다.
 */
const STATUSES: Readonly<Record<UiToolStatus, boolean>> = {
  done: true, needs_user: true, not_visible: true, disabled: true, denied: true, too_large: true, stale: true, user_editing: true,
  armed: true, awaiting_user: true, budget_exhausted: false,
};
export const MAX_ANSWER_CHARS = 65_536;

interface Pending {
  readonly owner: number;
  readonly thread: string;
  readonly resolve: (answer: UiCallAnswer) => void;
  readonly timer: NodeJS.Timeout;
}

export class AgentUiRelay {
  private readonly pending = new Map<string, Pending>();

  /** `send` 는 창이 없으면 false 이다. */
  constructor(private readonly send: (owner: number, request: UiCallRequest) => boolean) {}

  call(owner: number, request: Omit<UiCallRequest, "callId">): Promise<UiCallAnswer> {
    const callId = randomUUID();
    return new Promise((resolve) => {
      const timer = setTimeout(() => this.settle(callId, { status: "not_visible", text: "The window did not answer." }), UI_CALL_DEADLINE_MS);
      this.pending.set(callId, { owner, thread: request.threadId, resolve, timer });
      const deadline = Date.now() + UI_CALL_DEADLINE_MS;
      if (!this.send(owner, { ...request, callId, deadline })) this.settle(callId, { status: "not_visible", text: "The window is closed." });
    });
  }

  pendingThreads(owner: number, lastOwner?: (thread: string) => boolean): string[] {
    return [...new Set([...this.pending.values()]
      .filter(call => call.owner === owner || lastOwner?.(call.thread)).map(call => call.thread))];
  }

  /** 다른 창의 답, 모르는 호출, 모양이 틀린 답은 버린다. */
  answer(sender: number, callId: unknown, answer: unknown): void {
    if (typeof callId !== "string" || this.pending.get(callId)?.owner !== sender) return;
    const value = answer as Partial<UiCallAnswer> | null;
    const valid = typeof value === "object" && value !== null && typeof value.status === "string" &&
      Object.hasOwn(STATUSES, value.status) && STATUSES[value.status as UiToolStatus] &&
      typeof value.text === "string";
    if (!valid) { this.settle(callId, { status: "denied", text: "The window gave an invalid answer." }); return; }
    // 긴 답은 권한 거절이 아니다. 모델이 더 작게 읽도록 크기와 방법을 알린다.
    this.settle(callId, value.text!.length <= MAX_ANSWER_CHARS ? { status: value.status!, text: value.text! } : {
      status: "too_large",
      text: `The window answer has ${value.text!.length} chars; the limit is ${MAX_ANSWER_CHARS}. Read one surface, or one field with offset.`,
    });
  }

  /** 창이 닫히거나 다시 불러오면 그 창의 호출을 끝낸다. */
  dropOwner(owner: number): void {
    for (const [callId, pending] of this.pending) {
      if (pending.owner === owner) this.settle(callId, { status: "not_visible", text: "The window closed." });
    }
  }

  private settle(callId: string, answer: UiCallAnswer): void {
    const pending = this.pending.get(callId);
    if (!pending) return;
    this.pending.delete(callId);
    clearTimeout(pending.timer);
    pending.resolve(answer);
  }
}
