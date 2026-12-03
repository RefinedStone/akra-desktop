// 모델의 묻기(`ui_ask`)와 view(`ui_present`)에 사용자가 낸 답이다 (plan 36 §5.7).
// 답은 보통의 사용자 메시지 하나이다. Desktop 은 답한 상태를 따로 저장하지 않고, 대화 기록에서 이 모양을 찾는다.
//
// 메시지의 글 전체가 아래 JSON 하나이다. `ask_id` 와 `view_id` 중 하나만 있다.
//   {"akra_answer":{"ask_id":"<id>","values":{"<칸 이름>":<값>}}}
//   {"akra_answer":{"view_id":"<id>","values":{...}}}

export type AgentAnswerTarget = { readonly kind: "ask" | "view"; readonly id: string };
export interface AgentAnswer extends AgentAnswerTarget {
  readonly values: Readonly<Record<string, unknown>>;
}

const ID = /^[A-Za-z0-9_-]{1,64}$/;

export const isAgentAnswerId = (value: unknown): value is string => typeof value === "string" && ID.test(value);

const record = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === "object" && !Array.isArray(value);

export function agentAnswerMessage(answer: AgentAnswer): string {
  if (!isAgentAnswerId(answer.id)) throw new Error("답의 id 가 올바르지 않습니다.");
  const key = answer.kind === "ask" ? "ask_id" : "view_id";
  return JSON.stringify({ akra_answer: { [key]: answer.id, values: answer.values } }, null, 2);
}

/** 사용자 메시지의 글이 답이면 그 대상을 준다. 다른 글이면 null 이다. */
export function parseAgentAnswer(text: string): AgentAnswer | null {
  if (!text.includes("\"akra_answer\"")) return null;
  let parsed: unknown;
  try { parsed = JSON.parse(text); } catch { return null; }
  if (!record(parsed) || Object.keys(parsed).length !== 1 || !record(parsed.akra_answer)) return null;
  const body = parsed.akra_answer;
  if (!record(body.values) || Object.keys(body).length !== 2) return null;
  if (isAgentAnswerId(body.ask_id)) return { kind: "ask", id: body.ask_id, values: body.values };
  if (isAgentAnswerId(body.view_id)) return { kind: "view", id: body.view_id, values: body.values };
  return null;
}

/** `ui_ask` 의 도구 결과 글이다. 모델은 이 id 로 뒤에 올 답 메시지를 알아본다. 카드는 같은 글에서 id 를 읽는다. */
export const askResultText = (askId: string) =>
  `ask_id=${askId}. The user answers later in a user message {"akra_answer":{"ask_id":"${askId}","values":{...}}}. Do not wait for it in this turn.`;

export function askIdFromResult(text: string): string | null {
  const id = /^ask_id=([A-Za-z0-9_-]{1,64})\./.exec(text)?.[1];
  return id ?? null;
}

/** `ui_present` 의 도구 결과 글이다. view 의 `reply` 버튼은 이 id 를 가진 답 메시지를 보낸다. */
export const viewResultText = (viewId: string) =>
  `view_id=${viewId}. The view is shown in this conversation. A reply button answers later in a user message {"akra_answer":{"view_id":"${viewId}","values":{"action":"<id>"}}}. Do not wait for it in this turn.`;

export function viewIdFromResult(text: string): string | null {
  const id = /^view_id=([A-Za-z0-9_-]{1,64})\./.exec(text)?.[1];
  return id ?? null;
}
