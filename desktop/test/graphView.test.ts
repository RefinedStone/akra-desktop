import { expect, it } from "vitest";
import { ALL_HISTORY, filterSummary, readGraphView, saveGraphView, type GraphFilter } from "../src/renderer/git/graphView";

it("restores only the applied view of the requested working folder and resets it independently", () => {
  const storage = new Map<string, string>();
  const getStorage = () => ({ getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => storage.set(key, value), removeItem: (key: string) => storage.delete(key) });
  const feature: GraphFilter = { branch: { kind: "branch", name: "refs/heads/feature" }, author: "one", path: "src", message: "fix", hide: true };
  const thread: GraphFilter = { ...ALL_HISTORY, branch: { kind: "thread" } };
  saveGraphView("/a", feature, getStorage);
  expect(readGraphView("/b", getStorage)).toEqual(ALL_HISTORY);
  saveGraphView("/b", thread, getStorage);
  expect(readGraphView("/a", getStorage)).toEqual(feature);
  saveGraphView("/a", ALL_HISTORY, getStorage);
  expect(readGraphView("/a", getStorage)).toEqual(ALL_HISTORY);
  expect(readGraphView("/b", getStorage)).toEqual(thread);
});

it("names what an applied filter leaves out, and nothing for the whole history", () => {
  expect(filterSummary({ ...ALL_HISTORY, hide: true })).toBeNull();
  expect(filterSummary({ branch: { kind: "branch", name: "refs/remotes/origin/fix/a" }, author: "one", path: "src", message: "fix", hide: true }))
    .toBe("브랜치 origin/fix/a · 경로 src · 작성자 one · 메시지 fix · 맞는 커밋만");
  expect(filterSummary({ ...ALL_HISTORY, branch: { kind: "thread" } })).toBe("이 스레드의 브랜치");
});

it("keeps the graph usable when the browser denies access to storage itself", () => {
  const denied = (): never => { throw new Error("storage unavailable"); };
  expect(readGraphView("/a", denied)).toEqual(ALL_HISTORY);
  expect(() => saveGraphView("/a", ALL_HISTORY, denied)).not.toThrow();
});
