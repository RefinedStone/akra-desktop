import { describe, expect, it } from "vitest";
import { AgentAnswerClaims } from "../src/main/agentAnswerClaims";

const ask = { kind: "ask", id: "answer-1" };

describe("main-process agent answer claims", () => {
  it("serializes two windows for one answer without coupling different threads or kinds", () => {
    const claims = new AgentAnswerClaims();
    const token = claims.claim(1, "thread-a", ask)!;
    expect(token).toBeTruthy();
    expect(claims.claim(2, "thread-a", ask)).toBeNull();
    expect(claims.claim(2, "thread-b", ask)).toBeTruthy();
    expect(claims.claim(2, "thread-a", { ...ask, kind: "view" })).toBeTruthy();
    claims.finish(1, token, true);
    expect(claims.claim(2, "thread-a", ask)).toBeNull();
  });

  it("only the owning window can release a definitely unsent claim; stale tokens cannot release a newer one", () => {
    const claims = new AgentAnswerClaims();
    const token = claims.claim(1, "thread-a", ask)!;
    claims.finish(2, token, false);
    expect(claims.claim(2, "thread-a", ask)).toBeNull();
    claims.finish(1, token, false);
    const next = claims.claim(2, "thread-a", ask)!;
    expect(next).toBeTruthy();
    claims.finish(1, token, false);
    expect(claims.claim(1, "thread-a", ask)).toBeNull();
  });

  it("keeps an abandoned claim closed and rejects invalid targets", () => {
    const claims = new AgentAnswerClaims();
    claims.claim(1, "thread-a", ask);
    expect(claims.claim(2, "thread-a", ask)).toBeNull();
    expect(() => claims.claim(1, "thread-a", { kind: "unknown", id: "a" })).toThrow();
    expect(() => claims.claim(1, "thread-a", { kind: "ask", id: "../a" })).toThrow();
  });
});
