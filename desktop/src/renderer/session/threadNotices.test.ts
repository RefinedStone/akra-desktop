import { beforeEach, describe, expect, it } from "vitest";

import { applyThreadNotice, dismissNotices, noticeSummary, shownNotices, useThreadNotices } from "./threadNotices";

const mcp = (name: string, status: string, error: string | null = null, failureReason: string | null = null, environmentId: string | null = null) =>
  applyThreadNotice("t1", "mcpServer/startupStatus/updated", { threadId: "t1", name, environmentId, status, error, failureReason });
const shown = () => shownNotices(useThreadNotices.getState().byThread.t1 ?? [], useThreadNotices.getState().dismissed);

describe("thread notices", () => {
  beforeEach(() => useThreadNotices.setState({ byThread: {}, dismissed: [] }));

  it("keeps a server that failed until it starts", () => {
    mcp("docs", "starting");
    expect(shown()).toEqual([]);
    mcp("docs", "failed", "program not found");
    expect(shown()).toMatchObject([{ server: "docs", detail: "program not found" }]);
    mcp("docs", "ready");
    expect(shown()).toEqual([]);
  });

  it("keeps servers with the same name in different environments apart", () => {
    mcp("docs", "failed", "program not found", null, "remote");
    mcp("docs", "failed", "program not found");
    mcp("docs", "ready");
    expect(shown()).toMatchObject([{ server: "docs (remote)" }]);
  });

  it("shows a changed model only for its turn", () => {
    applyThreadNotice("t1", "model/rerouted", { threadId: "t1", turnId: "a", fromModel: "big", toModel: "small", reason: "highRiskCyberActivity" });
    mcp("docs", "failed");
    expect(noticeSummary(shown())).toBe("쓸 수 없는 MCP 서버: docs · 경고 1개");
    expect(applyThreadNotice("t1", "turn/started", { threadId: "t1", turn: { id: "b" } })).toBe(false);
    expect(noticeSummary(shown())).toBe("쓸 수 없는 MCP 서버: docs");
  });

  it("does not keep the text of a dismissed notice", () => {
    mcp("docs", "failed", "secret path");
    dismissNotices(shown());
    expect(useThreadNotices.getState().dismissed).toEqual([expect.stringMatching(/^[0-9a-f]{1,8}$/)]);
  });

  it("tells how to log in again", () => {
    mcp("docs", "failed", "401", "reauthenticationRequired");
    expect(shown()[0]!.text).toContain("codex mcp login docs");
  });

  it("hides a dismissed notice until its reason changes", () => {
    mcp("docs", "failed", "program not found");
    dismissNotices(shown());
    mcp("docs", "failed", "program not found");
    expect(shown()).toEqual([]);
    mcp("docs", "failed", "connection closed");
    expect(shown()).toHaveLength(1);
  });

  it("says in one line what is wrong", () => {
    applyThreadNotice("t1", "warning", { threadId: "t1", message: "Codex is ignoring 1 setting.\n  user: `x` is ignored." });
    expect(noticeSummary(shown())).toBe("Codex is ignoring 1 setting.");
    applyThreadNotice("t1", "warning", { threadId: "t1", message: "Second" });
    applyThreadNotice("t1", "warning", { threadId: "t1", message: "Second" });
    expect(noticeSummary(shown())).toBe("Codex is ignoring 1 setting. 외 1개");
    mcp("docs", "failed");
    mcp("crash", "failed");
    expect(noticeSummary(shown())).toBe("쓸 수 없는 MCP 서버: docs, crash · 경고 2개");
  });

  it("leaves other notifications to the conversation", () => {
    expect(applyThreadNotice("t1", "item/started", { threadId: "t1" })).toBe(false);
    expect(useThreadNotices.getState().byThread).toEqual({});
  });
});
