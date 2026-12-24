// 대화의 질문 목록과, 지금 읽는 답의 질문이다 (plan 59). 화면은 `question-nav` 자리에 있다.
import { createContext } from "react";

import type { TurnView } from "./transcript";
import { turnInput } from "./turnEnding";

export interface Question {
  readonly turnId: string;
  /** 질문의 첫 줄이다. */
  readonly text: string;
  readonly askedAt: number | null;
}

/** 턴마다 처음 쓴 글의 첫 줄이다. 이미지만 보낸 턴처럼 글이 없으면 넣지 않는다. */
export function questionsOf(turns: readonly TurnView[]): Question[] {
  return turns.flatMap((turn) => {
    const text = turnInput(turn).split("\n").find((line) => line.trim())?.trim();
    return text ? [{ turnId: turn.id, text, askedAt: turn.startedAt }] : [];
  });
}

export interface QuestionNav {
  readonly questions: readonly Question[];
  /** 화면 맨 위에 걸친 턴이다. 그 질문이 화면 위로 지나갔을 때만 있다. */
  readonly behind: string | null;
  goTo(turnId: string): void;
  /** 아직 읽지 않은 이전 턴이 있으면 읽는다. */
  readonly loadOlder: (() => void) | null;
}

export const QuestionNavContext = createContext<QuestionNav>({ questions: [], behind: null, goTo: () => undefined, loadOlder: null });
