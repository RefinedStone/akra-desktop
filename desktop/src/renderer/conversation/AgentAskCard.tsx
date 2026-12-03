// 대화 안의 모델이 폼으로 물은 카드이다 (plan 36 §5.7, `ui_ask`). 승인 카드(`ApprovalPrompt`)와 다른 컴포넌트이다:
// 모델의 글이 승인처럼 보이면 안 된다. 칸을 그리는 코드만 MCP 서버의 폼과 함께 쓴다.
// 카드는 도구 호출 항목에서 그리므로 다시 연 대화에서도 MCP 서버 없이 보인다. 답은 사용자 메시지 하나이다.
import { createContext, type FormEvent, useContext, useState } from "react";

import { agentAnswerMessage } from "../../shared/agentAnswer";
import { initialElicitationValue, validateElicitation } from "../../shared/elicitation";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { type AgentAsk, askFromItem } from "./agentAsk";
import { ElicitationFieldList } from "./ServerRequestForms";

export interface AgentAnswerChannel {
  /** 대화 기록에서 읽은, 이미 답한 묻기의 id 이다. */
  readonly answered: ReadonlySet<string>;
  /** 입력창과 같은 규칙으로 보낸다: 턴이 도는 중이면 추가 지시가 된다. 보낼 수 없는 대화(원격)는 null 이다. */
  readonly send: ((text: string) => Promise<void>) | null;
}

export const AgentAnswerContext = createContext<AgentAnswerChannel>({ answered: new Set(), send: null });

export function AgentAskCard({ item }: { item: Extract<ThreadItem, { type: "mcpToolCall" }> }) {
  const ask = askFromItem(item);
  if (ask) return <AskForm key={ask.askId} ask={ask} />;
  return item.status === "inProgress" ? null : <p className="muted agent-ask-note" data-testid="agent-ask-invalid">에이전트의 물음을 그릴 수 없습니다.</p>;
}

function AskForm({ ask }: { ask: AgentAsk }) {
  const { answered, send } = useContext(AgentAnswerContext);
  const [values, setValues] = useState<Record<string, unknown>>(() =>
    Object.fromEntries(ask.fields.map((field) => [field.name, initialElicitationValue(field)])));
  const [error, setError] = useState<string | null>(null);
  // 보낸 뒤 기록에 답이 오기 전에도 두 번 내지 못하게 한다.
  const [phase, setPhase] = useState<"idle" | "sending" | "sent">("idle");
  const done = phase === "sent" || answered.has(ask.askId);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (done || phase !== "idle" || !send) return;
    const result = validateElicitation([...ask.fields], values);
    if (result.error !== null) { setError(result.error); return; }
    setPhase("sending");
    send(agentAnswerMessage({ kind: "ask", id: ask.askId, values: result.content })).then(
      () => setPhase("sent"),
      (failure: unknown) => { setPhase("idle"); setError(failure instanceof Error ? failure.message : String(failure)); },
    );
  };
  return (
    <section className="agent-ask" role="group" aria-label="에이전트가 물음" data-testid="agent-ask" data-ask-id={ask.askId} data-state={done ? "answered" : "open"}>
      <header className="agent-ask-head">에이전트가 물음</header>
      <p className="agent-ask-message">{ask.message}</p>
      {done ? (
        <p className="muted" data-testid="agent-ask-answered">답했습니다. 답은 대화 기록에 있습니다.</p>
      ) : (
        <form noValidate onSubmit={submit}>
          <fieldset className="agent-ask-fields" disabled={phase !== "idle" || !send}>
            <ElicitationFieldList fields={ask.fields} values={values} onChange={(name, value) => {
              setValues((current) => ({ ...current, [name]: value }));
              setError(null);
            }} />
          </fieldset>
          <p className="muted agent-ask-warning">답은 대화 기록에 남습니다. 비밀 값을 넣지 마세요.</p>
          {error && <p role="alert" data-testid="agent-ask-error">{error}</p>}
          {send
            ? <button type="submit" className="button primary" disabled={phase !== "idle"} data-testid="agent-ask-submit">{phase === "sending" ? "보내는 중…" : "답 보내기"}</button>
            : <p className="muted">이 대화에서는 답을 보낼 수 없습니다.</p>}
        </form>
      )}
    </section>
  );
}
