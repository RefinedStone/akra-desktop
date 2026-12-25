// 모델이 일을 멈추지 않고 물은 질문(`request_user_input_async`)의 답이다. 답은 보통의 사용자 메시지 하나이고, Codex CLI 와
// Codex 앱이 보내는 모양과 같다 (codex-cli 0.177.1 의 `AsyncQuestionReply`).
const TAG = "send_user_message_question_reply";
const TOOL = "request_user_input_async";

export interface QuestionReply {
  /** 질문을 담은 `agentMessage` 의 id 와, 그 안의 자리이다. */
  readonly itemId: string;
  readonly index: number;
  readonly question: string;
  readonly answer: string;
}

export function questionReplyMessage(replies: readonly QuestionReply[]): string {
  const body = replies.map(({ itemId, index, question, answer }) => ({ questionItemId: JSON.stringify([TOOL, itemId, index]), question, answer }));
  return `<${TAG}>\n${JSON.stringify(body)}\n</${TAG}>`;
}

/** 사용자 메시지의 글이 질문의 답이면 그 답들을 준다. 다른 글이면 null 이다. */
export function parseQuestionReply(text: string): QuestionReply[] | null {
  const written = text.trim();
  if (!written.startsWith(`<${TAG}>`) || !written.endsWith(`</${TAG}>`)) return null;
  try {
    const body: unknown = JSON.parse(written.slice(TAG.length + 2, -(TAG.length + 3)));
    if (!Array.isArray(body) || body.length === 0) return null;
    return body.map(({ questionItemId, question, answer }: Record<string, unknown>) => {
      const [tool, itemId, index] = JSON.parse(String(questionItemId)) as unknown[];
      if (tool !== TOOL || typeof itemId !== "string" || typeof index !== "number" || typeof question !== "string" || typeof answer !== "string") throw new Error("unknown reply");
      return { itemId, index, question, answer };
    });
  } catch {
    return null;
  }
}
