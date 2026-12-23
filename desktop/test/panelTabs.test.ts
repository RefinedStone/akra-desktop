import { describe, expect, it } from "vitest";

import { allPanels, panelGroups, panels } from "../src/renderer/extensions/panelDefinitions";
import { fittingTabs } from "../src/renderer/views/fittingTabs";

describe("panel groups (plan 48)", () => {
  it("lists every panel once", () => {
    const grouped = panelGroups.flatMap((group) => [...group.ids]);
    expect([...grouped].sort()).toEqual(allPanels.map(({ id }) => id).sort());
    expect(panels.map(({ id }) => id)).toEqual(grouped);
  });
});

describe("fittingTabs", () => {
  const widths = [50, 50, 50, 50];
  it("shows every tab without the more button when they fit", () => {
    expect(fittingTabs(widths, 0, 206, 40)).toEqual([0, 1, 2, 3]);
    expect(fittingTabs(widths, 0, 205, 40)).toEqual([0, 1, 2]);
  });
  it("keeps the selected tab, in its place or as the last one", () => {
    expect(fittingTabs(widths, 1, 150, 40)).toEqual([0, 1]);
    expect(fittingTabs(widths, 3, 150, 40)).toEqual([0, 3]);
    expect(fittingTabs(widths, 3, 10, 40)).toEqual([3]);
  });
  it("never exceeds the room when more than the selected tab is shown", () => {
    for (let room = 100; room < 206; room += 1) for (let selected = 0; selected < 4; selected += 1) {
      const shown = fittingTabs(widths, selected, room, 40);
      expect(shown).toContain(selected);
      if (shown.length > 1) expect(shown.length * 52 + 40).toBeLessThanOrEqual(room);
    }
  });
  it("works without a selected tab", () => {
    expect(fittingTabs(widths, -1, 150, 40)).toEqual([0, 1]);
  });
});
