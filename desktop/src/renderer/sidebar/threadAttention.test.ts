import { expect, it } from "vitest";

import { attentionThreads } from "./threadAttention";

it("says the recap of Claude where nothing else is to say", () => {
  const thread = { id: "a", title: "A", updatedAt: 10, branch: null, failed: false, recap: "Two files are done" };
  const marks = { activeThreadIds: [] as string[], unreadThreadIds: [] as string[], pendingApprovals: [], questions: [] };
  const reason = (change: object, source: object = {}) => attentionThreads([{ cwd: "/work", threads: [{ ...thread, ...change }] }] as never, { ...marks, ...source } as never, [])[0]!.reason;
  expect(reason({})).toBe("Two files are done");
  expect(reason({ recap: undefined })).toBe("최근 스레드");
  expect(reason({ failed: true })).toBe("턴 실패");
  expect(reason({}, { activeThreadIds: ["a"] })).toBe("작업 진행 중");
  // 목록을 읽은 뒤에 이 창에서 턴이 돌았다.
  expect(reason({ updatedAt: 20, titleAt: 10 })).toBe("최근 스레드");
});
