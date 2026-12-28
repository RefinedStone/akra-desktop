// 모델이 대화에 그린 view 이다 (plan 36 §5.7, `ui_present`). 도구 호출 항목에서 그리므로 다시 연 대화에서도 MCP 서버
// 없이 보인다. 글은 Markdown 으로만 그리고 이미지는 그리지 않는다. 답 버튼은 묻기와 같은 사용자 메시지 하나를 보낸다.
import { useContext, useState } from "react";

import { agentAnswerMessage } from "../../shared/agentAnswer";
import type { AgentView, ViewAction, ViewPart } from "../../shared/agentView";
import { t } from "../../shared/i18n";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { AgentAnswerContext } from "./AgentAskCard";
import { openableReference, requestAkraReference } from "./akraReferenceLink";
import { viewFromItem } from "./agentView";
import { Markdown } from "./Markdown";
import { savedViewKey, saveView, useSavedViews } from "../savedViews/savedViews";
import { useConversationStore } from "../session/desktopStore";

type SendPhase = "idle" | "sending" | "sent";
/** 가상 스크롤이나 스레드 이동으로 카드가 내려가도 보낸 상태를 잃지 않는다. 이 창의 메모리에만 있다. */
const phases = new Map<string, SendPhase>();

/** 한 view 의 답 상태이다. view 안의 모든 `actions` 부품이 함께 쓴다: 답은 view 마다 하나이다. */
interface ReplyState {
  readonly hasReply: boolean;
  readonly answered: boolean;
  readonly live: boolean;
  readonly stale: boolean;
  readonly error: string | null;
  /** 열기 버튼을 쓸 수 있는지이다. 저장한 보기는 원래 스레드에서만 연다. */
  readonly canOpen?: boolean;
  reply(id: string): void;
}

export function AgentViewCard({ item }: { item: Extract<ThreadItem, { type: "mcpToolCall" }> }) {
  const presented = viewFromItem(item);
  return presented ? <ViewCard key={presented.viewId} viewId={presented.viewId} view={presented.view} /> : null;
}

function ViewCard({ viewId, view }: { viewId: string; view: AgentView }) {
  const { answeredViews, latestView, send } = useContext(AgentAnswerContext);
  const [phase, setPhase] = useState<SendPhase>(() => phases.get(viewId) ?? "idle");
  const [error, setError] = useState<string | null>(null);
  const update = (next: SendPhase) => { phases.set(viewId, next); setPhase(next); };
  const answered = phase === "sent" || answeredViews.has(viewId);
  // 가장 나중의 view 만 답을 받는다. 지난 view 의 답은 모델의 지금 맥락과 맞지 않을 수 있다.
  const live = !answered && phase === "idle" && latestView === viewId && send !== null;
  const sourceHost = useConversationStore((state) => state.sourceHost);
  const state: ReplyState = {
    canOpen: sourceHost === null,
    hasReply: view.parts.some((part) => part.type === "actions" && part.items.some((action) => action.type === "reply")),
    answered, live, stale: !answered && latestView !== viewId, error,
    reply: (id) => {
      // 같은 view 의 다른 버튼이 이미 보냈으면 보내지 않는다. 기록에 답이 오기 전에도 하나만 나간다.
      if (!live || !send || (phases.get(viewId) ?? "idle") !== "idle") return;
      update("sending");
      setError(null);
      send(agentAnswerMessage({ kind: "view", id: viewId, values: { action: id } })).then(
        () => update("sent"),
        (failure: unknown) => { update("idle"); setError(failure instanceof Error ? failure.message : String(failure)); },
      );
    },
  };
  return (
    <section className="agent-view" role="group" aria-label={t("conversation.agentShows")} data-testid="agent-view" data-view-id={viewId}>
      <ViewBody view={view} state={state} />
      {state.hasReply && answered && <p className="muted" data-testid="agent-view-answered">{t("conversation.answered")}</p>}
      {state.hasReply && state.stale && <p className="muted">{t("conversation.newerView")}</p>}
      {error && <p role="alert">{error}</p>}
      <SaveButton viewId={viewId} sourceHost={sourceHost} view={view} />
    </section>
  );
}

/** 사람이 누르면 이 view 를 "보기" 패널에 남긴다 (AU11). 모델은 저장하지 못한다. */
function SaveButton({ viewId, sourceHost, view }: { viewId: string; sourceHost: string | null; view: AgentView }) {
  // 표시는 실제 저장 목록에서 읽는다: 패널이나 다른 창에서 지우면 다시 "패널에 저장"이 된다.
  const entries = useSavedViews();
  const [failed, setFailed] = useState(false);
  const threadId = useConversationStore((state) => state.openThreadId);
  if (!threadId) return null;
  const source = { id: viewId, threadId, sourceHost };
  const key = savedViewKey(source);
  const saved = entries.some((entry) => savedViewKey(entry) === key);
  return (
    <div className="agent-view-actions">
      <button type="button" className="chip-button" onClick={() => setFailed(!saveView(source, view))} data-testid="agent-view-save">
        {saved ? t("conversation.viewSaved") : t("conversation.saveView")}
      </button>
      {failed && <span role="alert">{t("conversation.saveFailed")}</span>}
    </div>
  );
}

/** 답할 수 없는 자리(저장한 보기 패널)의 상태이다. 답 버튼은 꺼져 있다. */
const READ_ONLY: ReplyState = { canOpen: true, hasReply: false, answered: false, live: false, stale: false, error: null, reply: () => undefined };

/** view 의 제목과 부품이다. 대화의 카드와 저장한 보기 패널이 함께 쓴다. */
export function ViewBody({ view, state, canOpen = true }: { view: AgentView; state?: ReplyState; canOpen?: boolean }) {
  const shown = state ?? { ...READ_ONLY, canOpen };
  return (
    <>
      {view.title && <header className="agent-view-head">{view.title}</header>}
      {view.parts.map((part, index) => <Part key={index} part={part} state={shown} />)}
    </>
  );
}

function Part({ part, state }: { part: ViewPart; state: ReplyState }) {
  switch (part.type) {
    case "text":
      return <Markdown text={part.markdown} images={false} internalLinks={state.canOpen !== false} />;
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
      return <Actions actions={part.items} state={state} />;
  }
}

function Actions({ actions, state }: { actions: readonly ViewAction[]; state: ReplyState }) {
  return (
    <div className="agent-view-actions">
      {actions.map((action, index) => {
        if (action.type === "reply") {
          return <button key={index} type="button" className="button" disabled={!state.live} onClick={() => state.reply(action.id)} data-testid="agent-view-reply">{action.label}</button>;
        }
        // 사람의 누름이다. 답변의 `akra:` 링크와 같은 길(App 의 참조 사건)로 연다: 위치는 이 대화에 묶인다 (#3187).
        const reference = state.canOpen === false ? null : openableReference(action.target);
        return (
          <button key={index} type="button" className="button" disabled={!reference} title={action.target}
            onClick={() => reference && requestAkraReference(reference)} data-testid="agent-view-open">{action.label}</button>
        );
      })}
    </div>
  );
}
