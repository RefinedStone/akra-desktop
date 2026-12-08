// 모델의 묻기(`ui_ask`)를 대화 기록에서 읽는다 (plan 36 §5.7). 순수 함수이다.
// 카드는 도구 호출 항목의 인자와 결과로 그린다. 답한 상태는 뒤의 사용자 메시지에서 읽는다.
import { askIdFromResult, parseAgentAnswer } from "../../shared/agentAnswer";
import { AGENT_MCP_SERVER } from "../../shared/browserAgent";
import { type ElicitationField, elicitationFields } from "../../shared/elicitation";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";

type McpToolCall = Extract<ThreadItem, { type: "mcpToolCall" }>;

export interface AgentAsk {
  readonly askId: string;
  readonly message: string;
  readonly fields: readonly ElicitationField[];
}

export function isAskItem(item: ThreadItem): item is McpToolCall {
  return item.type === "mcpToolCall" && item.server === AGENT_MCP_SERVER && item.tool === "ui_ask";
}

/** 결과를 받은 묻기만 준다. 진행 중, 실패, 그릴 수 없는 스키마는 null 이다. */
export function askFromItem(item: McpToolCall): AgentAsk | null {
  const args = item.arguments as { message?: unknown; schema?: unknown } | null;
  const fields = elicitationFields(args?.schema);
  if (item.status !== "completed" || !fields || typeof args?.message !== "string") return null;
  for (const part of item.result?.content ?? []) {
    const text = (part as { text?: unknown } | null)?.text;
    if (typeof text !== "string") continue;
    try {
      const { status, result } = JSON.parse(text) as { status?: unknown; result?: unknown };
      const askId = status === "done" && typeof result === "string" ? askIdFromResult(result) : null;
      if (askId) return { askId, message: args.message, fields };
    } catch { /* 다른 글이다. */ }
  }
  return null;
}

/** 읽은 턴의 사용자 메시지에 있는 묻기의 답이다. 답은 묻기보다 뒤에 있으므로 묻기가 보이면 그 답도 읽은 턴에 있다. */
export const answeredAskIds = (turns: readonly { readonly items: readonly ThreadItem[] }[]) => answeredAgentIds(turns, "ask");

/** 묻기(`ask`) 또는 view(`view`)의 답한 id 이다. */
export function answeredAgentIds(turns: readonly { readonly items: readonly ThreadItem[] }[], kind: "ask" | "view"): ReadonlySet<string> {
  const ids = new Set<string>();
  for (const turn of turns) {
    for (const item of turn.items) {
      if (item.type !== "userMessage") continue;
      const text = item.content.flatMap((input) => (input.type === "text" ? [input.text] : [])).join("\n");
      const answer = parseAgentAnswer(text);
      if (answer?.kind === kind) ids.add(answer.id);
    }
  }
  return ids;
}
