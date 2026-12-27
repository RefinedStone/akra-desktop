import { expect, it } from "vitest";
import { deliveryProgress } from "./deliveryProgress";
import type { WorkingTree } from "./WorkingTreePanel";

const HEAD = "a".repeat(40), OTHER = "b".repeat(40);

function next({ files = [] as object[], pr = {}, ...summary }: { files?: object[]; pr?: object; [key: string]: unknown }) {
  const progress = deliveryProgress({
    panel: { phase: "loaded", result: { ok: true, branch: "feat/x", files: files.map((file) => ({ status: " M", ...file })), truncated: false } },
    branch: { phase: "loaded", summary: { ok: true, branch: "feat/x", remoteBranch: "origin/feat/x", headOid: HEAD, hasUnpushedCommits: false, commits: [], repository: "a/b", base: "origin/main",
      pullRequest: { number: 1, state: "OPEN", headOid: HEAD, baseBranch: "main", checks: "FAILURE", conflict: true, ...pr }, ...summary } },
    review: { reviewed: new Set() },
  } as unknown as WorkingTree);
  return [progress?.next?.label, progress?.receiveFirst];
}

it("puts the conflict of a PR before its old checks, and the commits that solve it before the conflict", () => {
  expect(next({})).toEqual(["충돌", false]);
  expect(next({ pr: { conflict: false } })).toEqual(["CI 실패", false]);
  // 충돌을 고치는 중이다.
  expect(next({ files: [{ path: "a.ts" }] })).toEqual(["검토 0/1", false]);
  expect(next({ headOid: OTHER, hasUnpushedCommits: true })).toEqual(["push", false]);
});

it("moves the work to a new branch before the commit, and has nothing to deliver from a clean landing branch", () => {
  const landing = { landing: true, pullRequest: null };
  expect(next({ ...landing, files: [{ path: "a.ts" }] })).toEqual(["검토 0/1", false]);
  expect(next({ ...landing, files: [{ path: "folder/", directory: true }] })).toEqual(["브랜치", false]);
  expect(next({ ...landing, commits: [{ sha: HEAD, pushed: false }], hasUnpushedCommits: true })).toEqual(["브랜치", false]);
  expect(next({ ...landing, commits: [{ sha: HEAD, pushed: true }] })).toEqual([undefined, undefined]);
  expect(next({ commits: [{ sha: HEAD, pushed: true }], pullRequest: null })).toEqual(["PR", false]);
});

it("stops at the conflict of an unfinished merge, because a file in conflict cannot be marked as reviewed", () => {
  expect(next({ files: [{ path: "a.ts", status: "UU" }, { path: "b.ts", status: " M" }] })).toEqual(["충돌", false]);
});

it("receives the commits of the PR first when only the remote branch moved", () => {
  const behind = { headOid: OTHER, pr: { checks: null } };
  expect(next({ ...behind, remoteAhead: { kind: "unfetched" } })).toEqual(["충돌", true]);
  expect(next({ ...behind, remoteAhead: { kind: "commits", tip: HEAD, count: 2, dropped: 0 } })).toEqual(["충돌", true]);
  expect(next({ ...behind, remoteAhead: { kind: "commits", tip: HEAD, count: 2, dropped: 1 } })).toEqual(["충돌", false]);
});

it("answers the open comments of a PR before its merge, also while the checks run", () => {
  const open = (pr: object) => next({ pr: { conflict: false, openComments: 2, ...pr } });
  expect(open({ checks: "SUCCESS" })).toEqual(["의견 2", false]);
  expect(open({ checks: "PENDING" })).toEqual(["의견 2", false]);
  expect(open({ checks: "FAILURE" })).toEqual(["CI 실패", false]);
  expect(open({ checks: "SUCCESS", openComments: undefined })).toEqual(["병합", false]);
  expect(open({ checks: "SUCCESS", state: "MERGED" })).toEqual([undefined, false]);
});
