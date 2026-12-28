import { describe, expect, it } from "vitest";

import { allPanels, panels, panelText } from "./panelDefinitions";

const find = (query: string) => panels.filter((panel) => panelText(panel).toLowerCase().includes(query.toLowerCase())).map(({ id }) => id);

describe("panelText", () => {
  // Enter 는 첫 줄을 연다. 다른 말이 늘어도 이름을 친 사람은 그 패널로 간다.
  it("puts the panel with the typed name first", () => {
    for (const panel of allPanels) expect(find(panel.label)[0], panel.label).toBe(panel.id);
  });

  it("finds a panel by its other words", () => {
    // 번역 안 함: 사람이 치는 말
    const words = { 깃허브: "work", github: "work", 승인: "issues", 리뷰: "review", git: "review", 브랜치: "graph", 계획: "docs", 터널: "tunnel", 디스크: "akra.storage-analysis", blog: "akra.tech-blog" };
    for (const [word, id] of Object.entries(words)) expect(find(word)[0], word).toBe(id);
  });
});
