import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterAll, expect, it, vi } from "vitest";

import { toPendingApproval } from "./approvals";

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
