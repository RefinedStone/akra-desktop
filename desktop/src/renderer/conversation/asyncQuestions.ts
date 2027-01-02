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
  const answered = new Set([...items, ...sent].flatMap(answeredIds));
  return items.filter((item): item is QuestionItem => asks(item) && !answered.has(item.id));
}

const asks = (item: ThreadItem): item is QuestionItem => item.type === "agentMessage" && (item.questions?.length ?? 0) > 0;

const answeredIds = (item: ThreadItem): string[] => item.type === "userMessage"
  ? item.content.flatMap((input) => input.type === "text" ? (parseQuestionReply(input.text) ?? []).map((reply) => reply.itemId) : []) : [];

/** 알림 하나를 본 뒤에 이 스레드에 남은 질문의 id 이다. 열지 않은 스레드에는 대화 기록이 없어서 알림으로만 안다. */
export function notedQuestions(waiting: readonly string[], method: string, params: unknown): readonly string[] {
  if (method === "turn/started") return [];
  if (method !== "item/completed") return waiting;
  const { item } = params as { item: ThreadItem };
  if (asks(item)) return waiting.includes(item.id) ? waiting : [...waiting, item.id];
  const answered = answeredIds(item);
  return answered.length > 0 ? waiting.filter((id) => !answered.includes(id)) : waiting;
}
