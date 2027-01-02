// 대화 안의 모델이 폼으로 물은 카드이다 (plan 36 §5.7, `ui_ask`). 승인 카드(`ApprovalPrompt`)와 다른 컴포넌트이다:
// 모델의 글이 승인처럼 보이면 안 된다. 칸을 그리는 코드만 MCP 서버의 폼과 함께 쓴다.
// 카드는 도구 호출 항목에서 그리므로 다시 연 대화에서도 MCP 서버 없이 보인다. 답은 사용자 메시지 하나이다.
import { createContext, type FormEvent, useContext, useState } from "react";

import { agentAnswerMessage } from "../../shared/agentAnswer";
import { initialElicitationValue, validateElicitation } from "../../shared/elicitation";
import { t } from "../../shared/i18n";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { type AgentAsk, askFromItem } from "./agentAsk";
import { ElicitationFieldList } from "./ServerRequestForms";

export interface AgentAnswerChannel {
  /** 대화 기록에서 읽은, 이미 답한 묻기의 id 이다. */
  readonly answered: ReadonlySet<string>;
  /** 대화 기록에서 읽은, 이미 답한 view 의 id 이다 (`ui_present`). */
  readonly answeredViews: ReadonlySet<string>;
  /** 가장 나중에 그린 view 의 id 이다. 이 view 의 답 버튼만 살아 있다. */
  readonly latestView: string | null;
  /** 입력창과 같은 규칙으로 보낸다: 턴이 도는 중이면 추가 지시가 된다. 보낼 수 없는 대화(원격)는 null 이다. */
  readonly send: ((text: string) => Promise<void>) | null;
}

export const AgentAnswerContext = createContext<AgentAnswerChannel>({ answered: new Set(), answeredViews: new Set(), latestView: null, send: null });

export function AgentAskCard({ item }: { item: Extract<ThreadItem, { type: "mcpToolCall" }> }) {
  const ask = askFromItem(item);
  if (ask) return <AskForm key={ask.askId} ask={ask} />;
  return item.status === "inProgress" ? null : <p className="muted agent-ask-note" data-testid="agent-ask-invalid">{t("conversation.askUnreadable")}</p>;
}

type AskPhase = "idle" | "sending" | "sent";
/**
 * 가상 스크롤이나 스레드 이동으로 카드가 내려가도 쓰던 값과 보낸 상태를 잃지 않는다. 이 창의 메모리에만 있다.
 * `ask_id` 는 묻기마다 새로 만든 값이라 열쇠로 충분하다.
 */
const drafts = new Map<string, { values: Record<string, unknown>; phase: AskPhase }>();

function AskForm({ ask }: { ask: AgentAsk }) {
  const { answered, send } = useContext(AgentAnswerContext);
  const [draft, setDraft] = useState(() => drafts.get(ask.askId) ?? {
    values: Object.fromEntries(ask.fields.map((field) => [field.name, initialElicitationValue(field)])), phase: "idle" as AskPhase,
  });
  const update = (patch: Partial<typeof draft>) => {
    const next = { ...(drafts.get(ask.askId) ?? draft), ...patch };
    drafts.set(ask.askId, next);
    setDraft(next);
  };
  const { values, phase } = draft;
  const [error, setError] = useState<string | null>(null);
  // 보낸 뒤 기록에 답이 오기 전에도 두 번 내지 못하게 한다.
  const done = phase === "sent" || answered.has(ask.askId);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (done || phase !== "idle" || !send || (drafts.get(ask.askId)?.phase ?? "idle") !== "idle") return;
    const result = validateElicitation([...ask.fields], values);
    if (result.error !== null) { setError(result.error); return; }
    update({ phase: "sending" });
    send(agentAnswerMessage({ kind: "ask", id: ask.askId, values: result.content })).then(
      () => update({ phase: "sent" }),
      (failure: unknown) => { update({ phase: "idle" }); setError(failure instanceof Error ? failure.message : String(failure)); },
    );
  };
  return (
    <section className="agent-ask" role="group" aria-label={t("conversation.agentAsks")} data-testid="agent-ask" data-ask-id={ask.askId} data-state={done ? "answered" : "open"}>
      <header className="agent-ask-head">{t("conversation.agentAsks")}</header>
      <p className="agent-ask-message">{ask.message}</p>
      {done ? (
        <p className="muted" data-testid="agent-ask-answered">{t("conversation.answered")}</p>
      ) : (
        <form noValidate onSubmit={submit}>
          <fieldset className="agent-ask-fields" disabled={phase !== "idle" || !send}>
            <ElicitationFieldList fields={ask.fields} values={values} onChange={(name, value) => {
              update({ values: { ...(drafts.get(ask.askId) ?? draft).values, [name]: value } });
              setError(null);
            }} />
          </fieldset>
          <p className="muted agent-ask-warning">{t("conversation.answerKept")}</p>
          {error && <p role="alert" data-testid="agent-ask-error">{error}</p>}
          {send
            ? <button type="submit" className="button primary" disabled={phase !== "idle"} data-testid="agent-ask-submit">{phase === "sending" ? t("conversation.sending") : t("conversation.sendAnswer")}</button>
            : <p className="muted">{t("conversation.answerNotAllowed")}</p>}
        </form>
      )}
    </section>
  );
}
