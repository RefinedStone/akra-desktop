import type { AgentAnswerTarget } from "./agentAnswer";

// 대화 안의 모델이 Desktop 화면을 다루는 UI 도구 묶음이다 (plan 36 §5.1, §5.2).
// 브라우저 도구와 같은 MCP 서버, broker, main 을 쓴다. 등록 하나가 묶음 여럿을 가진다.

/** 지금 내는 도구이다. 다음 조각이 `ui_invoke` 등을 더한다. broker 는 plan 의 표 전체를 이미 안다. */
export const UI_TOOL_NAMES = ["ui_snapshot", "ui_open", "ui_ask", "ui_present", "ui_fill", "ui_invoke", "ui_wait"] as const;
export type UiToolName = typeof UI_TOOL_NAMES[number];

export function isUiToolName(value: unknown): value is UiToolName {
  return UI_TOOL_NAMES.some((name) => name === value);
}

/**
 * 도구 답의 상태이다. `not_visible`: 그 스레드를 보이는 창이 없다. `needs_user`: 사용자가 열어야 한다.
 * `disabled`: 설정 또는 이 대화에서 꺼져 있다. `denied`: 허용하지 않는 대상이다. `too_large`: 창의 답이 한도를 넘었다.
 * `stale`: 모델이 준 판(revision)이나 값이 지금 값과 다르다. 다시 읽는다. 채우기(plan §5.4): `user_editing` 은 사용자가 그
 * 칸을 고치는 중이다, `armed` 는 준비된 버튼이 사용자를 기다린다. 누르기(plan §5.5): `awaiting_user` 는 commit 버튼을 준비했고
 * 사람이 누른다. `budget_exhausted`: 이 턴의 `ui_wait` 기다리기 예산(5분)을 다 썼다. main 이 센다 (plan 36 §5.6).
 */
export type UiToolStatus = "done" | "needs_user" | "not_visible" | "disabled" | "denied" | "too_large" | "stale" | "user_editing"
  | "armed" | "awaiting_user" | "budget_exhausted";

/** main 이 창에 보내는 UI 도구 호출이다. renderer 는 `answer` 로 답한다. */
export interface UiCallRequest {
  readonly callId: string;
  readonly threadId: string;
  readonly tool: UiToolName;
  readonly arguments: Readonly<Record<string, unknown>>;
  /** main 이 답을 기다리는 마지막 시각(epoch ms)이다. 창은 이 뒤에 받은 호출로 화면을 바꾸지 않는다. relay 가 넣는다. */
  readonly deadline?: number;
}

export interface UiCallAnswer {
  readonly status: UiToolStatus;
  /** 모델에게 보이는 글이다. 화면의 다른 글은 넣지 않는다. */
  readonly text: string;
}

/** 한 대화의 UI 도구 등록 상태이다. main 이 가지므로 그 대화를 보이는 모든 창이 같은 값을 본다. */
export interface AgentUiThreadState {
  readonly threadId: string;
  readonly registered: boolean;
  /** 사용자가 이 대화에서 끄면 false 이다. 등록이 없으면 false 이다. */
  readonly enabled: boolean;
  /** 등록이 회수된 뒤에도 대화별 OFF가 남아 있다. 화면에서 다시 켜고 등록할 수 있다. */
  readonly optedOut?: boolean;
}

export interface AgentUiBridge {
  claimReply(threadId: string, target: AgentAnswerTarget): Promise<string | null>;
  finishReply(token: string, dispatched: boolean): Promise<void>;
  /** main 이 이 창에 보낸 호출을 받는다. 답은 한 번만 보낸다. */
  onCall(listener: (request: UiCallRequest) => void): () => void;
  answer(callId: string, answer: UiCallAnswer): void;
  state(threadId: string): Promise<AgentUiThreadState>;
  setEnabled(threadId: string, enabled: boolean): Promise<AgentUiThreadState>;
  /** 등록, 해제, 끄기와 켜기를 모든 창에 알린다. */
  onState(listener: (state: AgentUiThreadState) => void): () => void;
  /** 보이는 창이 없는 대화에서 모델이 폼으로 물었다 (`ui_ask`). */
  onAsked(listener: (threadId: string) => void): () => void;
  /** 이 창이 그 대화의 새 턴을 보았다. main 은 턴이 바뀌면 `ui_wait` 예산을 새로 센다. */
  turn(threadId: string, turnId: string): void;
}
