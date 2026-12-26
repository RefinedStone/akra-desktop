import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterAll, expect, it, vi } from "vitest";

import { answerKey, toPendingApproval } from "./approvals";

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

it("keeps a written answer for the same request only", () => {
  const key = (turnId: string, question: string) => answerKey(toPendingApproval("item/tool/requestUserInput",
    { threadId: "t", turnId, itemId: "i", questions: [{ id: "q", header: "", question, options: null, isOther: false, isSecret: false }] }, 1)!);
  expect(key("u", "Which branch?")).toBe(key("u", "Which branch?"));
  // app-server 를 다시 켜면 요청의 번호가 처음부터 다시 간다.
  expect(key("next", "Which branch?")).not.toBe(key("u", "Which branch?"));
  expect(key("u", "Which tag?")).not.toBe(key("u", "Which branch?"));
});
