// 모델이 일을 계속하면서 물은 질문이다 (`agentMessage.questions`). 순수 함수이다.
import { parseQuestionReply } from "../../shared/questionReply";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";

export type QuestionItem = Extract<ThreadItem, { type: "agentMessage" }> & { questions: { title: string; options: string[] | null }[] };

/**
 * 마지막 턴의, 아직 답하지 않은 질문이다. 답은 뒤의 사용자 메시지에서 읽는다. 그 턴에 다른 추가 지시를 보내도 질문은 남고,
 * 새 턴이 시작되면 지나간 질문이다. `sent` 는 기록에 아직 없는 추가 지시이다.
 * shortcut: 한 항목의 질문 가운데 하나에라도 답이 있으면 답한 것으로 본다 (기록의 답한 항목 105개 가운데 1개만 일부 답이다). 다른 앱에서 나누어 답하는 일이 늘면 질문마다 본다.
 */
export function openQuestions(items: readonly ThreadItem[], sent: readonly ThreadItem[]): QuestionItem[] {
  const answered = new Set([...items, ...sent].flatMap((item) => item.type === "userMessage"
    ? item.content.flatMap((input) => input.type === "text" ? (parseQuestionReply(input.text) ?? []).map((reply) => reply.itemId) : []) : []));
  return items.filter((item): item is QuestionItem => item.type === "agentMessage" && (item.questions?.length ?? 0) > 0 && !answered.has(item.id));
}
