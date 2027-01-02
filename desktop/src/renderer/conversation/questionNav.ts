// 대화의 질문 목록과, 지금 읽는 답의 질문이다 (plan 59). 화면은 `QuestionBar.tsx` 이다.
import { t } from "../../shared/i18n";
import { heartbeatRequest } from "./heartbeat";
import type { TurnView } from "./transcript";
import { userText } from "./turnBlocks";

/** 앞 질문과 다음 질문으로 가는 키이다. */
export const QUESTION_KEYS = navigator.userAgent.includes("Mac") ? ["⌥↑", "⌥↓"] as const : ["Alt+↑", "Alt+↓"] as const;

/** 질문으로 가는 키가 대화에 보내는 사건이다. 질문이 하나라서 질문 줄이 없는 대화도 받는다. */
export const STEP_QUESTION = "akra:step-question";

export interface Question {
  /** 읽은 턴 가운데 순번이다. */
  readonly index: number;
  /** 질문의 첫 줄이다. */
  readonly text: string;
  readonly askedAt: number | null;
}

/** 턴마다 사람이 처음 쓴 글이나 예약 작업이 보낸 글의 첫 줄이다. 둘 다 없는 턴은 넣지 않는다. */
export function questionsOf(turns: readonly TurnView[]): Question[] {
  return turns.flatMap((turn, index) => {
    const scheduled = turn.items.map(heartbeatRequest).find((request) => request !== null);
    const asked = turn.items.flatMap((item) => item.type === "userMessage" ? [userText(item)] : []);
    if (!scheduled && asked.length === 0) return [];
    const text = (asked.join("\n") || scheduled || "").split("\n").find((line) => line.trim())?.trim();
    return [{ index, text: text ?? t("conversation.onlyAttachments"), askedAt: turn.startedAt }];
  });
}

/** 화면 맨 위에 걸친 턴의 질문이다. 사람의 글 없이 시작한 턴이면 그 앞의 질문이다. 아직 재지 않았으면(-1) 마지막 질문이다. */
export function questionAt(questions: readonly Question[], topIndex: number): Question | undefined {
  return topIndex < 0 ? questions.at(-1) : questions.findLast(({ index }) => index <= topIndex) ?? questions[0];
}
