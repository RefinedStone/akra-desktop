// 지금 브랜치의 거리이다 (plan 62): 모르는 것과 없는 것을 구별하고, 커밋이 빠지는 옮기기를 막는다.
import { describe, expect, it } from "vitest";

import { commitsSince, commitsToMove, inHistoryOf, neighborRow } from "../src/renderer/git/branchDistance";

const rows = (...lines: string[]) => lines.map((line) => { const [id = "", ...parents] = line.split(" "); return { id, parents }; });
const ids = (found: readonly { id: string }[] | null) => found && found.map((row) => row.id);
// mine2 - mine1 - fork - root 와 base2 - base1 - fork 이다.
const HISTORY = rows("mine2 mine1", "base2 base1", "mine1 fork", "base1 fork", "fork root", "root");

describe("commitsSince", () => {
  it("gives the commits of one side only", () => {
    expect(ids(commitsSince(HISTORY, "mine2", "base2"))).toEqual(["mine2", "mine1"]);
    expect(ids(commitsSince(HISTORY, "base2", "mine2"))).toEqual(["base2", "base1"]);
    expect(ids(commitsSince(HISTORY, "fork", "mine2"))).toEqual([]);
  });
  it("follows both parents of a merge", () => {
    const merged = rows("merge mine1 base2", "base2 fork", "mine1 fork", "fork");
    expect(ids(commitsSince(merged, "merge", "base2"))).toEqual(["merge", "mine1"]);
  });
  it("does not guess when the fork point is not read or a row is hidden", () => {
    expect(commitsSince(HISTORY.slice(0, 3), "mine2", "base2")).toBeNull();
    expect(commitsSince(HISTORY.filter((row) => row.id !== "mine1"), "mine2", "base2")).toBeNull();
    // 기준의 끝을 읽지 않았어도 갈라진 자리를 모르므로 답하지 않는다.
    expect(commitsSince(rows("mine2 mine1", "mine1 fork"), "mine2", "base2")).toBeNull();
  });
});

describe("commitsToMove", () => {
  it("takes every commit since the fork when nothing is picked", () => {
    expect(commitsToMove(HISTORY, "mine2", "base2", [])).toEqual({ commits: ["mine2", "mine1"] });
  });
  it("keeps the picks, newest first", () => {
    expect(commitsToMove(HISTORY, "mine2", "base2", ["mine1", "mine2"])).toEqual({ commits: ["mine2", "mine1"] });
  });
  it("refuses a move that would lose commits", () => {
    const reason = (move: ReturnType<typeof commitsToMove>) => "reason" in move ? move.reason : null;
    expect(reason(commitsToMove(HISTORY, "mine2", "fork", []))).toContain("이미 있는 커밋");
    expect(reason(commitsToMove(HISTORY.slice(0, 3), "mine2", "base2", []))).toContain("다 모릅니다");
    expect(reason(commitsToMove(rows("merge mine1 other", "base2 fork", "mine1 fork", "other fork", "fork"), "merge", "base2", []))).toContain("병합 커밋");
    const long = (count: number) => rows("base2 fork", ...Array.from({ length: count }, (_, index) => `c${index} ${index === count - 1 ? "fork" : `c${index + 1}`}`), "fork");
    expect(commitsToMove(long(32), "c0", "base2", [])).toHaveProperty("commits.length", 32);
    expect(reason(commitsToMove(long(33), "c0", "base2", []))).toContain("33개");
    expect(reason(commitsToMove(HISTORY, "mine2", "base2", Array.from({ length: 33 }, (_, index) => `p${index}`)))).toContain("32개");
  });
  it("moves a branch forward without a commit to remake", () => {
    expect(commitsToMove(HISTORY, "fork", "base2", [])).toEqual({ commits: [] });
  });
});

it("knows whether a commit is in the history of the branch", () => {
  expect(inHistoryOf(HISTORY, "fork", "mine2")).toBe(true);
  expect(inHistoryOf(HISTORY, "base2", "mine2")).toBe(false);
  expect(inHistoryOf(HISTORY, "fork", null)).toBe(false);
});

it("steps to the next row, inside the chosen scope", () => {
  expect(neighborRow(HISTORY, null, "mine2", 1)).toBe("base2");
  expect(neighborRow(HISTORY, new Set(["mine2", "mine1"]), "mine2", 1)).toBe("mine1");
  expect(neighborRow(HISTORY, new Set(["mine2", "mine1"]), "mine1", 1)).toBeNull();
  expect(neighborRow(HISTORY, null, "mine2", -1)).toBeNull();
});
