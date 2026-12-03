// 대화 안의 모델이 Desktop 화면을 다루는 UI 도구 묶음이다 (plan 36 §5.1, §5.2).
// 브라우저 도구와 같은 MCP 서버, broker, main 을 쓴다. 등록 하나가 묶음 여럿을 가진다.

/** 이 슬라이스(AU3)가 내는 도구이다. 다음 조각이 `ui_fill` 등을 더한다. broker 는 plan 의 표 전체를 이미 안다. */
export const UI_TOOL_NAMES = ["ui_snapshot", "ui_open"] as const;
export type UiToolName = typeof UI_TOOL_NAMES[number];

export function isUiToolName(value: unknown): value is UiToolName {
  return UI_TOOL_NAMES.some((name) => name === value);
}

/**
 * 도구 답의 상태이다. `not_visible`: 그 스레드를 보이는 창이 없다. `needs_user`: 사용자가 열어야 한다.
 * `disabled`: 설정 또는 이 대화에서 꺼져 있다. `denied`: 허용하지 않는 대상이다.
 */
export type UiToolStatus = "done" | "needs_user" | "not_visible" | "disabled" | "denied";

/** main 이 창에 보내는 UI 도구 호출이다. renderer 는 `answer` 로 답한다. */
export interface UiCallRequest {
  readonly callId: string;
  readonly threadId: string;
  readonly tool: UiToolName;
  readonly arguments: Readonly<Record<string, unknown>>;
}

export interface UiCallAnswer {
  readonly status: UiToolStatus;
  /** 모델에게 보이는 글이다. 화면의 다른 글은 넣지 않는다. */
  readonly text: string;
}

export interface AgentUiBridge {
  /** main 이 이 창에 보낸 호출을 받는다. 답은 한 번만 보낸다. */
  onCall(listener: (request: UiCallRequest) => void): () => void;
  answer(callId: string, answer: UiCallAnswer): void;
}
