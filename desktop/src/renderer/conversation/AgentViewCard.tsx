// 모델이 대화에 그린 view 이다 (plan 36 §5.7, `ui_present`). 도구 호출 항목에서 그리므로 다시 연 대화에서도 MCP 서버
// 없이 보인다. 글은 Markdown 으로만 그리고 이미지는 그리지 않는다. 답 버튼은 묻기와 같은 사용자 메시지 하나를 보낸다.
import { useContext, useState } from "react";

import { agentAnswerMessage } from "../../shared/agentAnswer";
import type { ViewAction, ViewPart } from "../../shared/agentView";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { AgentAnswerContext } from "./AgentAskCard";
import { openableReference, requestAkraReference } from "./akraReferenceLink";
import { viewFromItem } from "./agentView";
import { Markdown } from "./Markdown";

type SendPhase = "idle" | "sending" | "sent";
/** 가상 스크롤이나 스레드 이동으로 카드가 내려가도 보낸 상태를 잃지 않는다. 이 창의 메모리에만 있다. */
const phases = new Map<string, SendPhase>();

export function AgentViewCard({ item }: { item: Extract<ThreadItem, { type: "mcpToolCall" }> }) {
  const presented = viewFromItem(item);
  if (!presented) return null;
  const { viewId, view } = presented;
  return (
    <section className="agent-view" role="group" aria-label="에이전트가 보임" data-testid="agent-view" data-view-id={viewId}>
      {view.title && <header className="agent-view-head">{view.title}</header>}
      {view.parts.map((part, index) => <Part key={index} part={part} viewId={viewId} />)}
    </section>
  );
}

function Part({ part, viewId }: { part: ViewPart; viewId: string }) {
  switch (part.type) {
    case "text":
      return <Markdown text={part.markdown} images={false} />;
    case "table":
      return (
        <div className="agent-view-table">
          <table>
            <thead><tr>{part.columns.map((column, index) => <th key={index} scope="col">{column}</th>)}</tr></thead>
            <tbody>{part.rows.map((row, index) => <tr key={index}>{row.map((value, column) => <td key={column}>{value}</td>)}</tr>)}</tbody>
          </table>
        </div>
      );
    case "list": {
      const items = part.items.map((value, index) => <li key={index}>{value}</li>);
      return part.ordered ? <ol>{items}</ol> : <ul>{items}</ul>;
    }
    case "fields":
      return (
        <dl className="agent-view-fields">
          {part.items.map((field, index) => <div key={index}><dt>{field.label}</dt><dd>{field.value}</dd></div>)}
        </dl>
      );
    case "actions":
      return <Actions actions={part.items} viewId={viewId} />;
  }
}

function Actions({ actions, viewId }: { actions: readonly ViewAction[]; viewId: string }) {
  const { answeredViews, latestView, send } = useContext(AgentAnswerContext);
  const [phase, setPhase] = useState<SendPhase>(() => phases.get(viewId) ?? "idle");
  const [error, setError] = useState<string | null>(null);
  const update = (next: SendPhase) => { phases.set(viewId, next); setPhase(next); };
  const hasReply = actions.some((action) => action.type === "reply");
  const answered = phase === "sent" || answeredViews.has(viewId);
  // 가장 나중의 view 만 답을 받는다. 지난 view 의 답은 모델의 지금 맥락과 맞지 않을 수 있다.
  const live = !answered && phase === "idle" && latestView === viewId && send !== null;
  const reply = (id: string) => {
    if (!live || !send) return;
    update("sending");
    send(agentAnswerMessage({ kind: "view", id: viewId, values: { action: id } })).then(
      () => update("sent"),
      (failure: unknown) => { update("idle"); setError(failure instanceof Error ? failure.message : String(failure)); },
    );
  };
  return (
    <div className="agent-view-actions">
      {actions.map((action, index) => {
        if (action.type === "reply") {
          return <button key={index} type="button" className="button" disabled={!live} onClick={() => reply(action.id)} data-testid="agent-view-reply">{action.label}</button>;
        }
        const reference = openableReference(action.target);
        return (
          <button key={index} type="button" className="button" disabled={!reference} title={action.target}
            onClick={() => reference && requestAkraReference(reference)} data-testid="agent-view-open">{action.label}</button>
        );
      })}
      {hasReply && answered && <p className="muted" data-testid="agent-view-answered">답했습니다. 답은 대화 기록에 있습니다.</p>}
      {hasReply && !answered && latestView !== viewId && <p className="muted">더 나중의 보기가 있어 답할 수 없습니다.</p>}
      {error && <p role="alert">{error}</p>}
    </div>
  );
}
