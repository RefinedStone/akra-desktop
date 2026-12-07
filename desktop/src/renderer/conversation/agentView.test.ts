import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { agentAnswerMessage, askResultText, viewIdFromResult, viewResultText } from "../../shared/agentAnswer";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { answeredAgentIds } from "./agentAsk";
import { AgentViewCard } from "./AgentViewCard";
import { latestViewId, viewFromItem } from "./agentView";
import { turnBlocks } from "./turnBlocks";

type Call = Extract<ThreadItem, { type: "mcpToolCall" }>;
const view = {
  title: "확인",
  parts: [
    { type: "text", markdown: "**굵게** <b>raw</b> <script>alert(1)</script> ![logo](https://example.com/a.png)" },
    { type: "table", columns: ["파일"], rows: [["a.ts"]] },
    { type: "actions", items: [{ type: "reply", id: "approve", label: "올리기" }] },
  ],
};
function viewItem(viewId: string, overrides: Partial<Call> = {}): Call {
  return {
    type: "mcpToolCall", id: `call-${viewId}`, server: "akra_desktop", tool: "ui_present", status: "completed",
    arguments: { view },
    result: { content: [{ type: "text", text: JSON.stringify({ status: "done", result: viewResultText(viewId) }) }] },
    error: null, ...overrides,
  } as Call;
}
const user = (id: string, text: string) => ({ type: "userMessage", id, content: [{ type: "text", text, text_elements: [] }] }) as unknown as ThreadItem;

describe("agent view from history (plan 36 §5.7)", () => {
  it("reads the view_id back from the tool result text", () => {
    expect(viewIdFromResult(viewResultText("v-1"))).toBe("v-1");
    expect(viewIdFromResult(askResultText("v-1"))).toBeNull();
  });

  it("draws only a completed ui_present with a valid view and a view_id", () => {
    expect(viewFromItem(viewItem("v-1"))).toMatchObject({ viewId: "v-1", view });
    expect(viewFromItem(viewItem("v-1", { status: "inProgress", result: null }))).toBeNull();
    expect(viewFromItem(viewItem("v-1", { arguments: { view: { parts: [{ type: "html", html: "<b>x</b>" }] } } }))).toBeNull();
    expect(viewFromItem(viewItem("v-1", { server: "other" }))).toBeNull();
  });

  it("puts a valid view in its own block and leaves a wrong one as an ordinary tool step", () => {
    const wrong = viewItem("v-2", { id: "wrong", arguments: { view: { parts: [] } } });
    expect(turnBlocks([viewItem("v-1"), wrong]).map((block) => block.type)).toEqual(["view", "activity"]);
  });

  it("knows the latest view and the answered views", () => {
    const turns = [{ items: [viewItem("v-1")] }, { items: [viewItem("v-2"), user("u", agentAnswerMessage({ kind: "view", id: "v-1", values: { action: "approve" } }))] }];
    expect(latestViewId(turns)).toBe("v-2");
    expect(latestViewId([{ items: [user("u", "hi")] }])).toBeNull();
    expect([...answeredAgentIds(turns, "view")]).toEqual(["v-1"]);
    expect(answeredAgentIds(turns, "ask").size).toBe(0);
  });

  it("renders Markdown without raw HTML, scripts or remote images", () => {
    const html = renderToStaticMarkup(createElement(AgentViewCard, { item: viewItem("v-1") }));
    expect(html).toContain("<strong>굵게</strong>");
    expect(html).toContain("<th scope=\"col\">파일</th>");
    expect(html).toContain("logo");
    expect(html).not.toContain("<img");
    expect(html).not.toContain("<script");
    expect(html).not.toContain("<b>");
    // 보낼 수 없는 대화(기본 문맥)에서는 답 버튼이 꺼져 있다.
    expect(html).toMatch(/<button[^>]*disabled=""[^>]*data-testid="agent-view-reply"/);
  });
});
