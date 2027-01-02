import { afterEach, describe, expect, it, vi } from "vitest";

import type { Language } from "../../shared/i18n";

async function inLanguage(language: Language) {
  vi.resetModules();
  (await import("../../shared/i18n")).setLanguage(language);
  const { findPanels, panels } = await import("./panelDefinitions");
  return { panels, find: (query: string) => findPanels(panels, query).map(({ id }) => id) };
}

afterEach(() => vi.resetModules());

describe("findPanels", () => {
  // Enter 는 첫 줄을 연다. 다른 말이 늘어도 이름을 친 사람은 그 패널로 간다.
  it.each(["ko", "en"] as const)("puts the panel with the typed name first (%s)", async (language) => {
    const { panels, find } = await inLanguage(language);
    for (const panel of panels) expect(find(panel.label)[0], panel.label).toBe(panel.id);
  });

  it("finds a panel by its other words when no name matches", async () => {
    const { find } = await inLanguage("ko");
    // 번역 안 함: 사람이 치는 말
    const words = { 깃허브: "work", github: "work", 승인: "issues", 리뷰: "review", git: "review", 브랜치: "graph", 계획: "docs", 터널: "tunnel", 디스크: "akra.storage-analysis", blog: "akra.tech-blog" };
    for (const [word, id] of Object.entries(words)) expect(find(word)[0], word).toBe(id);
    expect(find("")).toHaveLength((await inLanguage("ko")).panels.length);
  });
});
