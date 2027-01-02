import { describe, expect, it, vi } from "vitest";

import { command, COMMANDS, commandForKey, commandMatches, PALETTE_ORDER, PALETTE_SEARCHED, shellGivesUp, type CommandSpec } from "../src/shared/commands";
import { availablePanels } from "../src/renderer/extensions/panelDefinitions";

/**
 * 단축키를 비교할 수 있는 글로 바꾼다. renderer 의 `KeyboardEvent.code` 와 메뉴의 accelerator 를 같은 모양으로 만든다.
 */
function shortcutIdentity(spec: CommandSpec): string[] {
  const fromCode = (code: string) =>
    code.startsWith("Key") ? code.slice(3) : ({ Backslash: "\\", Backquote: "`", BracketLeft: "[", BracketRight: "]", Comma: "," } as Record<string, string>)[code] ?? code;
  const keys = (spec.keys ?? []).map((code) => `Mod+${fromCode(code)}`);
  const menu = spec.accelerator ? [spec.accelerator.replace("CmdOrCtrl", "Mod")] : [];
  return [...keys, ...menu];
}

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
    const listed = [...PALETTE_ORDER, ...PALETTE_SEARCHED];
    expect(new Set(listed).size).toBe(listed.length);
    for (const id of listed) {
      expect(COMMANDS.find((spec) => spec.id === id)?.paletteIcon, id).toBeTruthy();
    }
  });

  it("offers new-window in palette searches without changing its native accelerator", () => {
    expect(PALETTE_SEARCHED.filter(id => id === "new-window")).toEqual(["new-window"]);
    expect(PALETTE_ORDER).toEqual([
      "new-thread", "fleet", "next-attention", "review", "graph", "graph-actions", "docs", "kernel", "issues", "work", "delegation", "saved-views", "browser", "tunnel", "skills", "terminal", "new-features", "theme", "settings",
    ]);
    expect(command("new-window")).toMatchObject({ paletteIcon: "popOut", accelerator: "CmdOrCtrl+Shift+N" });
    expect(commandMatches(command("new-window"), "new-window")).toBe(true);
  });

  it.each([["ko", "새 창"], ["ko", "new window"], ["en", "새 창"], ["en", "new window"]] as const)(
    "finds exactly one new-window command in %s with %s", async (language, query) => {
      // 명령의 이름과 검색어는 시작 언어로 모듈을 읽을 때 정한다.
      vi.resetModules();
      const { setLanguage } = await import("../src/shared/i18n");
      setLanguage(language);
      try {
        const localized = await import("../src/shared/commands");
        const ids = [...localized.PALETTE_ORDER, ...localized.PALETTE_SEARCHED];
        expect(ids.filter(id => localized.commandMatches(localized.command(id), query))).toEqual(["new-window"]);
      } finally {
        setLanguage("ko");
      }
    },
  );

  it("finds a command by its id, its name, and the words people use", () => {
    const found = (needle: string) => PALETTE_ORDER.filter((id) => commandMatches(command(id), needle));
    expect(found("다크")).toEqual(["theme"]);
    expect(found("linear")).toEqual(["work"]);
    expect(found("kern")).toEqual(["kernel"]);
    expect([found("새 대화"), found("새 스레드"), found("new thread")]).toEqual([["new-thread"], ["new-thread"], ["new-thread"]]);
    expect(found("없는 낱말")).toEqual([]);
  });

  it("finds the graph command by the English name of its button, and a new conversation by its old name", async () => {
    // 명령의 글은 모듈을 읽을 때 정한다. 영어로 시작한 앱처럼 새로 읽는다.
    vi.resetModules();
    const { setLanguage, t } = await import("../src/shared/i18n");
    setLanguage("en");
    const english = await import("../src/shared/commands");
    expect(t("git.cleanup")).toBe("Clean up branches");
    expect(english.PALETTE_ORDER.filter((id) => english.commandMatches(english.command(id), t("git.cleanup").toLowerCase()))).toEqual(["graph"]);
    expect(english.PALETTE_ORDER.filter((id) => english.commandMatches(english.command(id), "new thread"))).toEqual(["new-thread"]);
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
    // 터미널 안에서는 여닫는 글쇠만 앱의 것이다. Ctrl+J 를 쓰는 곳에서는 Ctrl+` 만 받는다.
    expect(["KeyJ", "Backquote", "KeyK", "KeyN"].filter((code) => shellGivesUp(code, false))).toEqual(["KeyJ", "Backquote"]);
    expect(["KeyJ", "Backquote", "KeyK", "KeyN"].filter((code) => shellGivesUp(code, true))).toEqual(["Backquote"]);
  });
});
