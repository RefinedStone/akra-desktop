// 모델이 그린 view(`ui_present`)를 대화 기록에서 읽는다 (plan 36 §5.7). 순수 함수이다.
// view 는 도구 호출 항목의 인자와 결과로 그린다. Desktop 은 view 를 따로 저장하지 않는다.
import { viewIdFromResult } from "../../shared/agentAnswer";
import { type AgentView, parseAgentView } from "../../shared/agentView";
import { AGENT_MCP_SERVER } from "../../shared/browserAgent";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";

export interface PresentedView {
  readonly viewId: string;
  readonly view: AgentView;
}

/** 결과를 받은 올바른 view 만 준다. 진행 중, 실패, 틀린 view 는 null 이다: 그 호출은 보통의 단계 줄로 보인다. */
export function viewFromItem(item: ThreadItem): PresentedView | null {
  if (item.type !== "mcpToolCall" || item.server !== AGENT_MCP_SERVER || item.tool !== "ui_present" || item.status !== "completed") return null;
  const view = parseAgentView((item.arguments as { view?: unknown } | null)?.view);
  if (!view) return null;
  for (const part of item.result?.content ?? []) {
    const text = (part as { text?: unknown } | null)?.text;
    if (typeof text !== "string") continue;
    try {
      const { status, result } = JSON.parse(text) as { status?: unknown; result?: unknown };
      const viewId = status === "done" && typeof result === "string" ? viewIdFromResult(result) : null;
      if (viewId) return { viewId, view };
    } catch { /* 다른 글이다. */ }
  }
  return null;
}

/** 읽은 턴에서 가장 나중에 그린 view 의 id 이다. 그 view 의 답 버튼만 살아 있다. */
export function latestViewId(turns: readonly { readonly items: readonly ThreadItem[] }[]): string | null {
  for (let turn = turns.length - 1; turn >= 0; turn--) {
    const items = turns[turn]!.items;
    for (let index = items.length - 1; index >= 0; index--) {
      const presented = viewFromItem(items[index]!);
      if (presented) return presented.viewId;
    }
  }
  return null;
}
