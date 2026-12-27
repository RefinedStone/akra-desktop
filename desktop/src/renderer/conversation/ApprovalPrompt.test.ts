import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterAll, expect, it, vi } from "vitest";

import { answerKey, mcpToolResponse, toPendingApproval } from "./approvals";

vi.stubGlobal("window", { localStorage: { getItem: () => null, setItem: () => undefined }, matchMedia: () => ({ matches: false }) });
afterAll(() => vi.unstubAllGlobals());

it("shows the network host and the write root that the answer allows", async () => {
  const { ApprovalDetails } = await import("./ApprovalPrompt");
  const render = (method: string, params: object) => renderToStaticMarkup(createElement(ApprovalDetails, {
    approval: toPendingApproval(method, { threadId: "t", turnId: "u", itemId: "i", ...params }, 1)!,
  }));
  expect(render("item/commandExecution/requestApproval", { kind: "command", networkApprovalContext: { host: "example.com", protocol: "https" } }))
    .toContain("네트워크 접속: <code>example.com</code> (https)");
  expect(render("item/fileChange/requestApproval", { grantRoot: "/repo/other" })).toContain("이 세션 동안 쓰기: <code>/repo/other</code>");
  expect(render("item/commandExecution/requestApproval", { kind: "command", command: "ls" })).not.toContain("approval-scope");
});

it("shows what a tool of an MCP server gets before the person allows it", () => {
  const ask = (meta: object | null, properties = {}) => toPendingApproval("mcpServer/elicitation/request", { threadId: "t", turnId: "u", serverName: "linear", mode: "form",
    message: 'Allow the linear MCP server to run tool "create_issue"?', requestedSchema: { type: "object", properties }, _meta: meta }, 1)!;
  const kind = { codex_approval_kind: "mcp_tool_call" };
  expect(ask({ ...kind, persist: ["session", "always"], tool_params: { team: "A" }, tool_params_display: [{ name: "title", value: "Fix it", display_name: "Title" }, { name: "labels", value: ["bug"], display_name: "labels" }] }))
    .toMatchObject({ kind: "mcpTool", tool: { name: "linear · create_issue", session: true, params: [{ name: "Title", value: "Fix it" }, { name: "labels", value: '["bug"]' }] } });
  expect(ask({ ...kind, persist: "session", tool_title: "Create", connector_name: "Linear", tool_params: { team: "A" } }).tool)
    .toEqual({ name: "Linear · Create", session: true, params: [{ name: "team", value: "A" }] });
  expect(ask({ ...kind, persist: "always" }).tool).toMatchObject({ session: false, params: [] });
  // 보일 목록이 깨졌으면 도구에 보낼 값을 그대로 보인다.
  for (const display of [[{ name: "team" }], [{ name: "team", value: "A" }, { value: "x" }], "x"]) {
    expect(ask({ ...kind, tool_params: { team: "A", size: null }, tool_params_display: display }).tool!.params).toEqual([{ name: "team", value: "A" }, { name: "size", value: "null" }]);
  }
  // 다른 요청과 칸이 있는 양식은 그대로 양식으로 보인다.
  for (const other of [ask(null), ask({ codex_approval_kind: "tool_suggestion" }), ask(kind, { a: { type: "string" } })]) expect(other).toMatchObject({ kind: "elicitation", elicitation: { serverName: "linear" } });
  expect(["accept", "acceptForSession", "decline"].map((decision) => mcpToolResponse(decision as "accept"))).toEqual([
    { action: "accept", content: null, _meta: null }, { action: "accept", content: null, _meta: { persist: "session" } }, { action: "decline", content: null, _meta: null }]);
});

it("keeps a written answer for the same request only", () => {
  const key = (turnId: string, question: string) => answerKey(toPendingApproval("item/tool/requestUserInput",
    { threadId: "t", turnId, itemId: "i", questions: [{ id: "q", header: "", question, options: null, isOther: false, isSecret: false }] }, 1)!);
  expect(key("u", "Which branch?")).toBe(key("u", "Which branch?"));
  // app-server 를 다시 켜면 요청의 번호가 처음부터 다시 간다.
  expect(key("next", "Which branch?")).not.toBe(key("u", "Which branch?"));
  expect(key("u", "Which tag?")).not.toBe(key("u", "Which branch?"));
});
