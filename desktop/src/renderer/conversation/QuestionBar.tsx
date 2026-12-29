// 긴 답을 읽는 동안 그 질문을 대화 위에 한 줄로 보이고, 앞의 질문으로 간다 (plan 59).
// 글 위에 겹치지 않고 제 자리를 차지한다: 겹치면 답의 첫 줄을 가린다. 질문이 화면에 있어도 남는다: 다른 질문을 이어서 고를 수 있다.
import { useMemo } from "react";

import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { PopMenu } from "../design/PopMenu";
import { relativeAge } from "../sidebar/threadStatus";
import { type Question, QUESTION_KEYS, questionAt, questionsOf } from "./questionNav";
import type { TurnView } from "./transcript";

export function QuestionBar({ turns, topTurnId, older, onGoTo, onStep }: {
  turns: readonly TurnView[];
  topTurnId: string | null;
  /** 아직 읽지 않은 이전 턴이 있을 때만 있다. */
  older: { label: string; load(): void } | null;
  onGoTo(turnId: string): void;
  /** 앞 질문(-1)이나 다음 질문(1)으로 간다. */
  onStep(step: -1 | 1): void;
}) {
  const questions = useMemo(() => questionsOf(turns), [turns]);
  const current = questionAt(questions, turns.findIndex(({ id }) => id === topTurnId));
  const goTo = ({ index }: Question) => onGoTo(turns[index]!.id);
  // 질문이 하나이면 스레드의 제목이 이미 그 질문이다.
  if (!current || (questions.length < 2 && !older)) return null;
  return <nav className="question-bar" aria-label={t("conversation.questions")} data-testid="question-bar">
    <div className="column">
      <button type="button" className="question-current" title={t("conversation.toThisQuestion", { question: current.text })} onClick={() => goTo(current)} data-testid="question-current">
        <Icon name="arrowUp" size={12} /><span>{current.text}</span>
      </button>
      <PopMenu name={t("conversation.questionList")} label icon="chevronDown" testId="question-list">{(close) => <div className="question-list">
        {older && <button type="button" className="muted" onClick={older.load} data-testid="question-older">{older.label}</button>}
        {questions.map((question) => <button key={turns[question.index]!.id} type="button" title={question.text} aria-current={question === current || undefined}
          onClick={() => { close(); goTo(question); }} data-testid="question">
          <span className="question-text">{question.text}</span>
          {question.askedAt !== null && <span className="menu-hint">{relativeAge(question.askedAt, Date.now())}</span>}
        </button>)}
      </div>}</PopMenu>
      <button type="button" className="icon-button" title={t("conversation.previousQuestion", { key: QUESTION_KEYS[0] })} onClick={() => onStep(-1)} data-question-step="-1"><Icon name="chevronUp" size={13} /></button>
      <button type="button" className="icon-button" title={t("conversation.nextQuestion", { key: QUESTION_KEYS[1] })} onClick={() => onStep(1)} data-question-step="1"><Icon name="chevronDown" size={13} /></button>
    </div>
  </nav>;
}
