import { expect, it } from "vitest";
import type { WorkingTree } from "../conversation/WorkingTreePanel";
import { folderState } from "./folderState";

const state = (files: object[], summary?: object) => folderState({
  panel: { phase: "loaded", cwd: "/app", revision: 1, result: { ok: true, branch: "feat/a", files, truncated: false } },
  branch: summary ? { phase: "loaded", summary: { ok: true, branch: "feat/a", headOid: "a", pullRequest: null, ...summary } } : { phase: "loading" },
} as unknown as WorkingTree);

it("says what a new conversation in this folder would start from", () => {
  expect(state([])).toEqual(["feat/a"]);
  expect(state([{ untracked: false }, { untracked: true }, { untracked: true }], { remoteAhead: { kind: "commits", count: 3, dropped: 0 } }))
    .toEqual(["feat/a", "바뀐 파일 1개", "새 파일 2개", "원격에 새 커밋 3개"]);
  expect(state([], { pullRequest: { number: 7, state: "MERGED", headOid: "a" } })).toEqual(["feat/a", "PR #7 병합됨"]);
  // 같은 이름의 옛 PR 과, 이 브랜치가 버린 커밋은 알리지 않는다.
  expect(state([], { pullRequest: { number: 7, state: "MERGED", headOid: "b" }, remoteAhead: { kind: "commits", count: 3, dropped: 1 } })).toEqual(["feat/a"]);
  expect(state([], { branch: "dev", remoteAhead: { kind: "commits", count: 3, dropped: 0 } })).toEqual(["feat/a"]);
});
