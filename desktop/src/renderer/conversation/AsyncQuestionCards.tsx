// 모델이 일을 계속하면서 물은 질문의 카드이다. 뒤의 과정에 밀려 올라가지 않게 입력창 위에 둔다.
// 승인 카드와 모양이 다르다: 모델의 글이 승인처럼 보이면 안 된다.
import { type FormEvent, type KeyboardEvent, useId } from "react";
import { create } from "zustand";
import { useShallow } from "zustand/react/shallow";

import { t } from "../../shared/i18n";
import { questionReplyMessage } from "../../shared/questionReply";
import { Icon } from "../design/icons";
import { useConversationStore } from "../session/desktopStore";
import { useSettings } from "../session/settingsStore";
import { openQuestions, type QuestionItem } from "./asyncQuestions";
import { isSendKey } from "./composerKeys";
import { Markdown } from "./Markdown";
import { waitingSteers } from "./steers";

/** `choice` 는 고른 선택지의 자리이고, null 이면 직접 쓴 `text` 이다. */
interface Answer { choice: number | null; text: string }
interface Draft { answers: Answer[]; later: boolean; phase: "idle" | "sending" | "sent"; error: string | null }
/** 다른 대화에 다녀와도 쓰던 답과 보내기의 결과가 남는다. 이 창의 메모리에만 있다. 질문의 id 는 물을 때마다 새 값이다. */
const useDrafts = create<Readonly<Record<string, Draft>>>(() => ({}));

function QuestionCard({ item, onAnswer }: { item: QuestionItem; onAnswer(text: string): Promise<void> }) {
  const { questions } = item;
  const name = useId();
  // 모델은 추천하는 답을 맨 앞에 둔다.
  const draft: Draft = useDrafts((drafts) => drafts[item.id])
    ?? { answers: questions.map(({ options }) => ({ choice: options?.length ? 0 : null, text: "" })), later: false, phase: "idle", error: null };
  const update = (patch: Partial<Draft>) => useDrafts.setState((drafts) => ({ [item.id]: { ...(drafts[item.id] ?? draft), ...patch } }));
  const setAnswer = (index: number, answer: Partial<Answer>) =>
    update({ answers: draft.answers.map((current, at) => at === index ? { ...current, ...answer } : current) });
  const written = questions.map(({ options }, index) => {
    const { choice, text } = draft.answers[index]!;
    return choice === null ? text.trim() : options![choice]!;
  });
  const ready = draft.phase === "idle" && written.every(Boolean);
  const submit = (event?: FormEvent) => {
    event?.preventDefault();
    if (!ready) return;
    update({ phase: "sending", error: null });
    onAnswer(questionReplyMessage(questions.map(({ title }, index) => ({ itemId: item.id, index, question: title, answer: written[index]! })))).then(
      () => update({ phase: "sent" }),
      (failure: unknown) => update({ phase: "idle", error: failure instanceof Error ? failure.message : String(failure) }),
    );
  };
  if (draft.phase === "sent") return null;
  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (!isSendKey(event, useSettings.getState().sendKey)) return;
    event.preventDefault();
    submit();
  };
  return (
    <section className="question-card" aria-label={t("conversation.modelQuestion")} data-testid="async-question" data-item-id={item.id}>
      <header>
        <Icon name="message" />
        <strong>{questions.length > 1 ? t("conversation.modelQuestions", { count: questions.length }) : t("conversation.modelQuestion")}</strong>
        <button type="button" className="ghost" aria-expanded={!draft.later} onClick={() => update({ later: !draft.later })}>{draft.later ? t("conversation.answerNow") : t("conversation.later")}</button>
      </header>
      {!draft.later && (
        <form onSubmit={submit}>
          {questions.map(({ title, options }, index) => {
            const { choice, text } = draft.answers[index]!;
            const label = `${name}-${index}`;
            return (
              <div key={index} className="question-field" role={options?.length ? "radiogroup" : "group"} aria-labelledby={label}>
                <div id={label}><Markdown text={title} images={false} /></div>
                {options?.map((option, at) => (
                  <label key={at} className="approval-option">
                    <input type="radio" name={label} checked={choice === at} onChange={() => setAnswer(index, { choice: at })} />
                    <span>{option}</span>
                  </label>
                ))}
                <div className="approval-option">
                  {!!options?.length && <input type="radio" name={label} aria-label={t("conversation.writeOwn")} checked={choice === null} onChange={() => setAnswer(index, { choice: null })} />}
                  <textarea rows={1} value={text} aria-label={options?.length ? t("conversation.ownAnswer") : t("conversation.answer")} placeholder={options?.length ? t("conversation.writeOwn") : t("conversation.writeAnswer")} data-testid="async-question-text"
                    onClick={() => setAnswer(index, { choice: null })} onChange={(event) => setAnswer(index, { choice: null, text: event.target.value })} onKeyDown={onKeyDown} />
                </div>
              </div>
            );
          })}
          {draft.error && <p className="error" role="alert">{draft.error}</p>}
          <button type="submit" className="button primary" disabled={!ready} data-testid="async-question-send">{draft.phase === "sending" ? t("conversation.sending") : t("conversation.sendAnswer")}</button>
        </form>
      )}
    </section>
  );
}

/** `onAnswer` 는 입력창과 같은 규칙으로 보낸다: 턴이 도는 중이면 추가 지시가 된다. */
export function AsyncQuestionCards({ onAnswer }: { onAnswer(text: string): Promise<void> }) {
  const open = useConversationStore(useShallow((state) => {
    const turn = state.transcript?.threadId === state.openThreadId ? state.transcript?.turns.at(-1) : undefined;
    return turn ? openQuestions(turn.items, waitingSteers(state.steers, state.transcript).map(({ item }) => item)) : [];
  }));
  if (open.length === 0) return null;
  return <div className="questions">{open.map((item) => <QuestionCard key={item.id} item={item} onAnswer={onAnswer} />)}</div>;
}
