import { afterEach, expect, it, vi } from "vitest";

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";

import { newerThan } from "./newFeatures";

const build = (...days: number[]) => days.map((day) => ({ id: `${day}`, at: `2026-12-0${day}T00:00:00.000Z`, title: `feature ${day}` }));

afterEach(() => { vi.unstubAllGlobals(); });

it("announces a newer build once and lists the newer features first", async () => {
  const stored = new Map([["akra.newFeaturesSeen", build(1)[0]!.at]]);
  const localStorage = { getItem: (key: string) => stored.get(key) ?? null, setItem: (key: string, value: string) => { stored.set(key, value); }, removeItem: (key: string) => { stored.delete(key); } };
  vi.stubGlobal("localStorage", localStorage);
  vi.stubGlobal("window", { localStorage, setInterval: () => 0, clearInterval: () => {}, addEventListener: () => {}, matchMedia: () => ({ matches: false, addEventListener: () => {} }) });
  vi.stubGlobal("document", { activeElement: null });
  vi.stubGlobal("__NEW_FEATURES__", build(3, 2, 1));
  vi.resetModules();
  const { announceNewFeatures, NewFeaturesDialog } = await import("./NewFeaturesDialog");
  const { useUiStore } = await import("../session/uiStore");
  announceNewFeatures();
  announceNewFeatures();
  expect(useUiStore.getState().toasts.map(({ text, action }) => [text, action?.label])).toEqual([["새 기능 2개가 들어왔습니다.", "보기"]]);
  useUiStore.getState().toasts[0]!.action!.run();
  expect(useUiStore.getState().overlay).toBe("new-features");
  const groups = renderToStaticMarkup(createElement(NewFeaturesDialog)).split("<h3>").slice(1);
  expect(groups[0]).toMatch(/^지난번 빌드 뒤로.*feature 3.*feature 2/);
  expect(groups[1]).toContain("feature 1");
});

it("finds what came after the newest feature seen so far", () => {
  const open = (seen: string | null, features: ReturnType<typeof build>) => {
    const next = newerThan(seen, features);
    return { fresh: next.fresh.map(({ id }) => id), seen: next.seen.slice(9, 10) };
  };
  const at = (day: number) => build(day)[0]!.at;
  expect(open(null, build(3, 2, 1))).toEqual({ fresh: [], seen: "3" });
  expect(open(at(1), build(3, 2, 1))).toEqual({ fresh: ["3", "2"], seen: "3" });
  expect(open(at(1), build(5, 4))).toEqual({ fresh: ["5", "4"], seen: "5" });
  // 옛 빌드로 갔다가 돌아와도 본 것을 다시 알리지 않는다.
  expect(open(at(3), build(2, 1))).toEqual({ fresh: [], seen: "3" });
  expect(open(at(3), build(3, 2, 1))).toEqual({ fresh: [], seen: "3" });
  expect(open(at(3), [])).toEqual({ fresh: [], seen: "3" });
});
