import { describe, expect, it } from "vitest";

import { command, COMMANDS, commandForKey, commandMatches, PALETTE_ORDER, shortcutIdentity } from "../src/shared/commands";
import { availablePanels } from "../src/renderer/extensions/panelDefinitions";

describe("command table (#2840)", () => {
  it("has one entry per id and one command per shortcut", () => {
    const ids = COMMANDS.map((spec) => spec.id);
    expect(new Set(ids).size).toBe(ids.length);
    const shortcuts = COMMANDS.flatMap((spec) => shortcutIdentity(spec).map((key) => [key, spec.id] as const));
    const owners = new Map<string, string>();
    for (const [key, id] of shortcuts) {
      expect(owners.get(key), `${key} is used by ${owners.get(key)} and ${id}`).toBeUndefined();
      owners.set(key, id);
    }
  });

  it("lists every palette command once with an icon", () => {
    expect(new Set(PALETTE_ORDER).size).toBe(PALETTE_ORDER.length);
    for (const id of PALETTE_ORDER) {
      expect(COMMANDS.find((spec) => spec.id === id)?.paletteIcon, id).toBeTruthy();
    }
  });

  it("finds a command by its id, its name, and the words people use", () => {
    const found = (needle: string) => PALETTE_ORDER.filter((id) => commandMatches(command(id), needle));
    expect(found("다크")).toEqual(["theme"]);
    expect(found("linear")).toEqual(["work"]);
    expect(found("kern")).toEqual(["kernel"]);
    expect(found("없는 낱말")).toEqual([]);
  });

  it("offers only the panels that are on", () => {
    const ids = (extensions: string[], on = false) => availablePanels({ goal: on, delegation: on, dotJobs: on, extensions }).map(({ id }) => id);
    for (const id of ["goal", "delegation", "dot-jobs", "akra.tech-blog"] as const) {
      expect(ids([])).not.toContain(id);
      expect(ids(["akra.tech-blog"], true)).toContain(id);
    }
  });

  it("finds commands by key position, including the second terminal key", () => {
    expect(commandForKey("KeyK")).toBe("palette");
    expect(commandForKey("Backquote")).toBe("terminal");
    expect(commandForKey("KeyQ")).toBeNull();
  });
});
