// MCP hub 의 쓰기 도구 호출 승인 카드이다 (#2830). 스레드와 상관없이 창 아래쪽에 보인다. 허용하면 Gateway 가 그
// 호출 한 번을 실행하고, 거부하거나 답하지 않으면 실행하지 않는다.
import { useState } from "react";

import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { useSettledClicks } from "../design/useSettledClicks";
import { type McpWriteApprovalRequest, useMcpWriteApprovals } from "../session/mcpWriteApprovals";

const ARGUMENT_PREVIEW_CHARS = 600;

/** 짧은 미리보기를 보이고, 길면 허용하기 전에 전체 인수를 펼쳐 볼 수 있게 한다. */
export function ArgumentsView({ value }: { value: unknown }) {
  const text = JSON.stringify(value, null, 2) ?? "";
  if (text.length <= ARGUMENT_PREVIEW_CHARS) return <pre className="approval-command">{text}</pre>;
  return (
    <>
      <pre className="approval-command">{`${text.slice(0, ARGUMENT_PREVIEW_CHARS)}…`}</pre>
      <details className="mcp-write-arguments" data-testid="mcp-write-arguments">
        <summary>{t("conversation.allArguments", { count: text.length })}</summary>
        <pre className="approval-command">{text}</pre>
      </details>
    </>
  );
}

type Answer = (id: string, approve: boolean) => Promise<void>;

function McpWriteApproval({ request, onAnswer }: { request: McpWriteApprovalRequest; onAnswer: Answer }) {
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const answer = (approve: boolean) => {
    setSending(true);
    setError(null);
    onAnswer(request.id, approve)
      .catch((cause: unknown) => setError(cause instanceof Error ? cause.message : String(cause)))
      .finally(() => setSending(false));
  };
  return (
    <div className="approval-card" role="alertdialog" aria-label={t("conversation.mcpWriteApproval")} data-testid="mcp-write-approval">
      <header>
        <Icon name="alert" />
        <strong>{t("conversation.mcpWriteApproval")}</strong>
        <span className="approval-cwd">{request.server} / {request.tool}</span>
      </header>
      <p>{t("conversation.mcpWriteHint")}</p>
      <ArgumentsView value={request.arguments} />
      {error && <p role="alert">{t("conversation.approvalNotSent", { reason: error })}</p>}
      <div className="approval-buttons">
        <button type="button" className="button primary" disabled={sending} onClick={() => answer(true)} data-testid="mcp-write-approve">{t("common.allow")}</button>
        <button type="button" className="button" disabled={sending} onClick={() => answer(false)} data-testid="mcp-write-decline">{t("common.deny")}</button>
      </div>
    </div>
  );
}

export function McpWriteApprovals({ onAnswer }: { onAnswer: Answer }) {
  const requests = useMcpWriteApprovals((state) => state.requests);
  const cards = useSettledClicks(requests.map(({ id }) => id).join());
  if (requests.length === 0) return null;
  return (
    <section ref={cards} className="mcp-write-approvals" data-testid="mcp-write-approvals">
      {requests.map((request) => <McpWriteApproval key={request.id} request={request} onAnswer={onAnswer} />)}
    </section>
  );
}
