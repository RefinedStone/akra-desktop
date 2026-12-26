import { expect, it } from "vitest";

import { mergeWorkspaceFolders, useDesktopStore } from "../session/desktopStore";
import { attentionThreads } from "./threadAttention";

it("says the recap of Claude where nothing else is to say", () => {
  const thread = { id: "a", title: "A", updatedAt: 10, branch: null, failed: false, recap: "Two files are done" };
  const marks = { activeThreadIds: [] as string[], unreadThreadIds: [] as string[], pendingApprovals: [], questions: [] };
  const reason = (change: object, source: object = {}) => attentionThreads([{ cwd: "/work", threads: [{ ...thread, ...change }] }] as never, { ...marks, ...source } as never, [])[0]!.reason;
  expect(reason({})).toBe("Two files are done");
  expect(reason({ recap: undefined })).toBe("최근 스레드");
  expect(reason({ failed: true })).toBe("턴 실패");
  expect(reason({}, { activeThreadIds: ["a"] })).toBe("작업 진행 중");
});

it("keeps the recap of the newest list until a turn runs here", () => {
  const listed = (updatedAt: number, recap?: string) => [{ cwd: "/work", threads: [{ id: "a", title: "A", updatedAt, branch: null, failed: false, ...(recap ? { recap } : {}) }] }];
  const recapOf = (folders: ReturnType<typeof mergeWorkspaceFolders>) => folders[0]!.threads[0]!.recap;
  let folders = listed(10) as ReturnType<typeof mergeWorkspaceFolders>;
  for (const [updatedAt, recap] of [[20, "first"], [30, "second"], [40, undefined], [50, "third"]] as const) {
    folders = mergeWorkspaceFolders(folders, listed(updatedAt, recap));
    expect(recapOf(folders)).toBe(recap);
  }
  // 한 응답에 같은 대화의 옛 사본이 뒤에 있을 수 있다.
  expect(recapOf(mergeWorkspaceFolders(folders, [...listed(60, "fourth"), ...listed(5, "old")]))).toBe("fourth");

  useDesktopStore.setState({ folders, activeThreadIds: [] });
  useDesktopStore.getState().setThreadActive("a", true);
  expect(recapOf(useDesktopStore.getState().folders)).toBeUndefined();
  // 턴이 시작하기 전에 보낸 요청의 응답이 뒤에 왔다.
  useDesktopStore.getState().mergeFolders(listed(50, "third"));
  expect(recapOf(useDesktopStore.getState().folders)).toBeUndefined();
});
