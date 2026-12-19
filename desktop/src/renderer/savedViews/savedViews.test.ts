import { describe, expect, it } from "vitest";

import { parseSavedViews, SAVED_VIEW_LIMIT, type SavedView, withoutSavedView, withSavedView } from "./savedViews";

const view = { title: "현황", parts: [{ type: "text", markdown: "열린 PR 2개" }] };
const entry = (id: string): SavedView => ({ id, threadId: "t1", view: view as SavedView["view"], savedAt: "2026-12-10T00:00:00.000Z" });

describe("saved views", () => {
  it("keeps only entries that pass the view check", () => {
    const raw = JSON.stringify([
      entry("a"),
      { id: "b", savedAt: "x", view: { parts: [{ type: "html", html: "<script>" }] } },
      { id: 3, threadId: "t1", savedAt: "x", view },
      { id: "c", savedAt: "x", view },
      "junk",
    ]);
    expect(parseSavedViews(raw).map((saved) => saved.id)).toEqual(["a"]);
  });

  it("reads broken or missing storage as an empty list", () => {
    expect(parseSavedViews(null)).toEqual([]);
    expect(parseSavedViews("{not json")).toEqual([]);
    expect(parseSavedViews("{}")).toEqual([]);
  });

  it("puts a new save first, replaces the same view, and keeps the limit", () => {
    const list = withSavedView([entry("a"), entry("b")], { ...entry("b"), savedAt: "2026-12-11T00:00:00.000Z" });
    expect(list.map((saved) => [saved.id, saved.savedAt.slice(0, 10)])).toEqual([["b", "2026-12-11"], ["a", "2026-12-10"]]);
    const full = Array.from({ length: SAVED_VIEW_LIMIT }, (_, index) => entry(String(index)));
    expect(withSavedView(full, entry("new"))).toHaveLength(SAVED_VIEW_LIMIT);
    expect(withSavedView(full, entry("new"))[0]!.id).toBe("new");
  });

  it("keeps legacy or invalid sources distinct from an explicitly local view", () => {
    const legacy = entry("a");
    const local = { ...legacy, sourceHost: null };
    const parsed = parseSavedViews(JSON.stringify([legacy, { ...legacy, sourceHost: 7 }, local]));
    expect(parsed.map((saved) => saved.sourceHost)).toEqual([undefined, undefined, null]);
    expect(withSavedView([legacy], local)).toEqual([local, legacy]);
  });

  it("saves, replaces and removes only the matching host, thread and view", () => {
    const local = { ...entry("a"), sourceHost: null };
    const remote = { ...entry("a"), sourceHost: "cloud" };
    const others = [local, { ...remote, sourceHost: "second" }, { ...remote, threadId: "t2" }, entry("b")];
    const list = parseSavedViews(JSON.stringify(withSavedView(others, remote)));
    expect(list).toEqual([remote, ...others]);
    expect(withSavedView(list, remote)).toEqual(list);
    expect(withoutSavedView(list, remote)).toEqual(others);
  });
});
