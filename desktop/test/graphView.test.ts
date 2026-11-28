import { afterEach, expect, it, vi } from "vitest";
import { ALL_HISTORY, readGraphView, saveGraphView, type GraphFilter } from "../src/renderer/git/graphView";

afterEach(() => vi.unstubAllGlobals());

it("restores only the applied view of the requested working folder and resets it independently", () => {
  const storage = new Map<string, string>();
  vi.stubGlobal("window", { localStorage: { getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => storage.set(key, value), removeItem: (key: string) => storage.delete(key) } });
  const feature: GraphFilter = { branch: { kind: "branch", name: "refs/heads/feature" }, author: "one", path: "src", message: "fix", hide: true };
  const thread: GraphFilter = { ...ALL_HISTORY, branch: { kind: "thread" } };
  saveGraphView("/a", feature);
  expect(readGraphView("/b")).toEqual(ALL_HISTORY);
  saveGraphView("/b", thread);
  expect(readGraphView("/a")).toEqual(feature);
  saveGraphView("/a", ALL_HISTORY);
  expect(readGraphView("/a")).toEqual(ALL_HISTORY);
  expect(readGraphView("/b")).toEqual(thread);
});
