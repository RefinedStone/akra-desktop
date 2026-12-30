import { expect, it } from "vitest";

import type { Said } from "../../shared/akraWork";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { canPick, charCount, contextFailure, dayOf, pieceAt, saidNumber, talkedProjects, talkPlace } from "./contextView";

const line = (number: number, extra: Partial<Said>): Said => ({ number, who: "akra", text: "", at: 0, workId: null, workspace: "/fixture", answers: [], ...extra });
const offer = (...ids: string[]) => ids.map((projectId) => ({ projectId, name: projectId }));

it("splits a source at its first two colons only", () => {
  expect(talkPlace('codex:thread-1:["turn:1","item:2"]')).toEqual({ provider: "codex", threadId: "thread-1", turnId: "turn:1" });
  expect(talkPlace("claude:talk-1:item-1")).toEqual({ provider: "claude", threadId: "talk-1", turnId: null });
  expect(talkPlace("codex:thread-1:[]")).toEqual({ provider: "codex", threadId: "thread-1", turnId: null });
  for (const wrong of ["", "codex", "codex::x", "web:thread:x", "12"]) expect(talkPlace(wrong)).toBeNull();
  expect(["12", "0", "1:2", "-1", ""].map(saidNumber)).toEqual([12, null, null, null, null]);
});

it("closes a question after a pick or a newer question with the same project in the same folder", () => {
  const ask = line(2, { projectCandidates: offer("a", "b") });
  expect(canPick([line(1, { who: "me", projectId: "a" }), ask, line(3, { who: "me" })], ask)).toBe(true);
  expect(canPick([ask, line(3, { who: "me", projectId: "b" })], ask)).toBe(false);
  expect(canPick([ask, line(3, { projectCandidates: offer("b", "c") })], ask)).toBe(false);
  // 번호가 있으면 그 물음에만 답한 말이다. 다른 창에서 앞의 물음에 답했을 수 있다.
  expect([1, 2].map((questionNumber) => canPick([ask, line(3, { who: "me", projectId: "b", questionNumber })], ask))).toEqual([true, false]);
  // 다른 폴더의 말과 다른 후보는 이 물음의 답이 아니다.
  expect(canPick([ask, line(3, { who: "me", projectId: "a", workspace: "/other" }), line(4, { who: "me", projectId: "c" }), line(5, { projectCandidates: offer("c", "d") })], ask)).toBe(true);
});

it("follows the project of the latest line that has one", () => {
  const piece = (projectId: string) => ({ pieceId: "x", projectId, kind: "fact", status: "current", ask: null, text: "", sourceKind: "said", sourceRef: "1", sourceVersion: null, seenAt: 0 }) as const;
  expect(talkedProjects([line(1, { readPieces: [piece("a")] }), line(2, { readPieces: [piece("b"), piece("a")] }), line(3, {})])).toEqual(["b", "a"]);
  expect(talkedProjects([line(1, { readPieces: [piece("b")] }), line(2, { who: "me", projectId: "a" })])).toEqual(["a", "b"]);
  expect(talkedProjects([line(1, {})])).toEqual([]);
});

it("puts talks in the order they were held, and falls back to the day they were read", () => {
  expect([{ seenAt: 9, saidAt: 2 }, { seenAt: 3 }, { seenAt: 9, saidAt: 0 }].map(pieceAt)).toEqual([2, 3, 0]);
});

it("names the day of this computer, with the year when it is not this year", () => {
  const newYear = new Date(2026, 0, 1), day = (...at: [number, number, number, number, number]) => dayOf(new Date(...at).getTime(), newYear);
  expect([day(2026, 0, 1, 0, 0), day(2026, 0, 1, 23, 59)]).toEqual(["1월 1일", "1월 1일"]);
  expect(day(2025, 11, 31, 23, 59)).toBe("2025년 12월 31일");
});

it("says why a change did not happen without repeating the Gateway text", () => {
  const code = (message: string, number = -32000) => contextFailure(new JsonRpcError(number, message));
  expect(["project_context_disabled", "project_context_stale", "project_context_ask_person", "piece_missing", "invalid_piece", "secret_in_text", "cannot_cover"].map((each) => code(each)))
    .toEqual(["off", "changed", "ask", "missing", "invalid", "secret", "refused"].map((each) => `akra.context.failed.${each}`));
  expect([code("project storage error", -32603), contextFailure(new Error("timeout"))]).toEqual(["akra.context.failed.unknown", "akra.context.failed.unknown"]);
  expect(charCount("가😀")).toBe(2);
});
