import { expect, test, vi } from "vitest";

vi.mock("electron", () => ({}));

const { readChatSession } = await import("../src/main/delegatedChatAccount");

test("a signed-out session body asks for login, also without a Gateway account", () => {
  expect(readChatSession({})).toEqual({ readiness: "login_required", accountMatch: "unknown" });
  expect(readChatSession({ WARNING_BANNER: "x" }, "acct")).toEqual({ readiness: "login_required", accountMatch: "unknown" });
});

test("a signed-in session compares the account only when the Gateway gives one", () => {
  const body = { user: { id: "u" }, accessToken: "t", account: { id: "acct" } };
  expect(readChatSession(body, "acct")).toEqual({ readiness: "ready", accountMatch: "match" });
  expect(readChatSession(body, "other")).toEqual({ readiness: "ready", accountMatch: "mismatch" });
  expect(readChatSession(body)).toEqual({ readiness: "ready", accountMatch: "unknown" });
});

test("an unknown body shape stays unknown", () => {
  expect(readChatSession(null)).toEqual({ readiness: "unknown", accountMatch: "unknown" });
  expect(readChatSession({ user: { id: "u" } })).toEqual({ readiness: "unknown", accountMatch: "unknown" });
  for (const body of [[], { error: "unavailable" }, { WARNING_BANNER: 123 }, { account: { id: "acct" } }]) {
    expect(readChatSession(body, "acct")).toEqual({ readiness: "unknown", accountMatch: "unknown" });
  }
});
