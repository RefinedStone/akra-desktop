import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { GitBranchSummary, GitPullRequest } from "../../shared/bridge";
import { CHECKS_CONFIRM_MS, CHECKS_RECHECK_MS, ChecksWatch } from "./checksWatch";

const pr = (change: Partial<GitPullRequest> = {}): GitPullRequest =>
  ({ number: 7, title: "", url: "", state: "OPEN", isDraft: false, baseBranch: "dev", checks: "PENDING", ...change });
const summary = (pullRequest: GitPullRequest | null, pullRequestError: string | null = null): GitBranchSummary =>
  ({ ok: true, branch: "feat/x", remoteBranch: null, repository: null, base: null, commits: [], truncated: false, pullRequest, pullRequestError });

let now: GitBranchSummary;
const read = vi.fn(async () => now);
const done = vi.fn();
let watch: ChecksWatch<string>;
beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("window", globalThis);
  read.mockClear();
  done.mockClear();
  now = summary(pr());
  watch = new ChecksWatch(read, done);
});
afterEach(() => { watch.stop(); vi.useRealTimers(); vi.unstubAllGlobals(); });

it("tells once that the checks failed, with the place that showed them last", async () => {
  watch.show("/a", now, "first");
  watch.show("/a", now, "second");
  await vi.advanceTimersByTimeAsync(CHECKS_RECHECK_MS);
  expect(done).not.toHaveBeenCalled();
  now = summary(pr({ checks: "FAILURE" }));
  await vi.advanceTimersByTimeAsync(CHECKS_RECHECK_MS * 5);
  expect(done.mock.calls).toMatchObject([[{ cwd: "/a", root: "/a", pr: { number: 7 }, passed: false, place: "second" }]]);
  expect(read).toHaveBeenCalledTimes(2);
});

it("reads once more before it tells that the checks passed", async () => {
  watch.show("/a", { ...now, root: "/" } as GitBranchSummary, "place");
  now = summary(pr({ checks: "SUCCESS" }));
  await vi.advanceTimersByTimeAsync(CHECKS_RECHECK_MS);
  expect(done).not.toHaveBeenCalled();
  now = summary(pr()); // 다음 작업이 생겼다.
  await vi.advanceTimersByTimeAsync(CHECKS_CONFIRM_MS);
  expect(done).not.toHaveBeenCalled();
  now = summary(pr({ checks: "SUCCESS" }));
  await vi.advanceTimersByTimeAsync(CHECKS_RECHECK_MS + CHECKS_CONFIRM_MS);
  expect(done.mock.calls).toMatchObject([[{ cwd: "/a", root: "/", pr: { number: 7 }, passed: true, place: "place" }]]);
  expect(read.mock.calls.at(-1)).toEqual(["/a", true]);
});

it.each(["SUCCESS", "FAILURE"] as const)("drops an answer (%s) that is older than what the screen showed", async (late) => {
  watch.show("/a", now, "place");
  let answer = (_: GitBranchSummary) => {};
  read.mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
  await vi.advanceTimersByTimeAsync(CHECKS_RECHECK_MS);
  const shown = summary(pr({ checks: late === "SUCCESS" ? "SUCCESS" : "PENDING" }));
  watch.show("/a", shown, "place");
  answer(summary(pr({ checks: late })));
  await vi.advanceTimersByTimeAsync(0);
  expect(done).not.toHaveBeenCalled();
  now = shown;
  await vi.advanceTimersByTimeAsync(CHECKS_CONFIRM_MS);
  expect(done).toHaveBeenCalledTimes(late === "SUCCESS" ? 1 : 0);
});

it("reads again when the screen showed the folder during a background read, and nothing after it stopped", async () => {
  let answer = (_: GitBranchSummary) => {};
  const slow = () => read.mockImplementationOnce(() => new Promise((resolve) => { answer = resolve; }));
  slow();
  const looked = watch.look("/a", "background");
  watch.show("/a", summary(pr({ number: 8 })), "screen");
  now = summary(pr({ number: 8 }));
  answer(summary(null)); // PR 을 열기 전의 답이다.
  await looked;
  now = summary(pr({ number: 8, checks: "FAILURE" }));
  await vi.advanceTimersByTimeAsync(CHECKS_RECHECK_MS);
  expect(done.mock.calls).toMatchObject([[{ pr: { number: 8 }, passed: false, place: "background" }]]);

  slow();
  const late = watch.look("/b", "background");
  watch.stop();
  answer(summary(pr()));
  await late;
  expect(vi.getTimerCount()).toBe(0);
});

it("says nothing about checks that never ran here, a merged request, a conflict, another request or a failed read", async () => {
  watch.show("/a", summary(pr({ checks: "SUCCESS" })), "place");
  watch.show("/b", summary(pr({ conflict: true })), "place");
  await vi.advanceTimersByTimeAsync(CHECKS_RECHECK_MS * 2);
  expect(read).not.toHaveBeenCalled();
  watch.show("/a", now, "place");
  now = summary(pr({ checks: "FAILURE" }), "gh failed");
  await vi.advanceTimersByTimeAsync(CHECKS_RECHECK_MS);
  now = summary(pr({ state: "MERGED", checks: "SUCCESS" }));
  await vi.advanceTimersByTimeAsync(CHECKS_RECHECK_MS * 2);
  watch.show("/a", summary(pr()), "place");
  now = summary(pr({ conflict: true, checks: "FAILURE" }));
  await vi.advanceTimersByTimeAsync(CHECKS_RECHECK_MS * 2);
  watch.show("/a", summary(pr()), "place");
  now = summary(pr({ number: 8, checks: "FAILURE" }));
  await vi.advanceTimersByTimeAsync(CHECKS_RECHECK_MS * 2);
  expect(done).not.toHaveBeenCalled();
});

it("stops asking about checks that never end", async () => {
  watch.show("/a", now, "place");
  await vi.advanceTimersByTimeAsync(3 * 3_600_000);
  const asked = read.mock.calls.length;
  await vi.advanceTimersByTimeAsync(3_600_000);
  expect(read).toHaveBeenCalledTimes(asked);
  expect(done).not.toHaveBeenCalled();
});
