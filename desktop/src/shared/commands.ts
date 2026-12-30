// 앱 명령 표이다 (#2840). 팔레트, 단축키 창, renderer 의 단축키 처리, main 의 앱 메뉴가 이 표 하나를 읽는다.
// 명령 하나를 더하면 세 곳에 함께 나온다. 동작(무엇을 하는지)은 각 프로세스가 id 로 정한다.
import { t } from "./i18n";

export type CommandId =
  | "palette"
  | "new-thread"
  | "sidebar"
  | "right-panel"
  | "terminal"
  | "find"
  | "composer"
  | "back"
  | "forward"
  | "fleet"
  | "next-attention"
  | "review"
  | "graph-actions"
  | "graph"
  | "kernel"
  | "issues"
  | "browser"
  | "tunnel"
  | "work"
  | "delegation"
  | "saved-views"
  | "docs"
  | "skills"
  | "new-features"
  | "theme"
  | "shortcuts"
  | "diagnostics"
  | "settings"
  | "new-window"
  | "zoom-in"
  | "zoom-out"
  | "zoom-reset";

export interface CommandSpec {
  id: CommandId;
  /** 단축키 창과 메뉴의 이름이다. */
  title: string;
  /** 팔레트의 이름이다. 없으면 `title` 이다. */
  paletteTitle?: string;
  /** 이름에 없지만 사람이 찾을 때 쓰는 낱말이다. 화면에는 보이지 않는다. */
  words?: string;
  /** 팔레트에 보일 때의 아이콘 이름이다. 없으면 팔레트에 없다. */
  paletteIcon?: string;
  /**
   * renderer 가 처리하는 `Cmd/Ctrl` + 글쇠이다. 값은 `KeyboardEvent.code` 이다 (한글 입력 상태에서도 같은 자리).
   * Shift·Alt 조합은 받지 않는다.
   */
  keys?: readonly string[];
  /** main 의 앱 메뉴가 처리하는 단축키이다 (Electron accelerator). */
  accelerator?: string;
  /** 단축키 창에 보일 글쇠 글이다. `Cmd/Ctrl` 표시는 앞에 붙인다. */
  keyLabel?: string;
}

export const COMMANDS: readonly CommandSpec[] = [
  { id: "palette", title: t("common.palette"), keys: ["KeyK"], keyLabel: "K" },
  { id: "new-thread", title: t("common.newThread"), paletteIcon: "pencil", keys: ["KeyN"], keyLabel: "N", words: t("commands.newThreadWords") },
  { id: "sidebar", title: t("commands.sidebar"), paletteIcon: "panel", keys: ["KeyB"], keyLabel: "B" },
  { id: "right-panel", title: t("commands.rightPanel"), paletteIcon: "panel", keys: ["Backslash"], keyLabel: "\\" },
  { id: "terminal", title: t("commands.terminal"), paletteIcon: "terminal", keys: ["KeyJ", "Backquote"], keyLabel: "J", words: t("commands.terminalWords") },
  { id: "settings", title: t("common.settings"), paletteTitle: t("commands.settings"), paletteIcon: "sliders", accelerator: "CmdOrCtrl+,", keyLabel: ",", words: t("commands.settingsWords") },
  { id: "back", title: t("commands.back"), keys: ["BracketLeft"], keyLabel: "[" },
  { id: "forward", title: t("commands.forward"), keys: ["BracketRight"], keyLabel: "]" },
  { id: "find", title: t("commands.findInPlace"), keys: ["KeyF"], keyLabel: "F" },
  { id: "composer", title: t("commands.composer"), keys: ["KeyL"], keyLabel: "L" },
  { id: "zoom-in", title: t("commands.zoomIn"), accelerator: "CmdOrCtrl+Plus", keyLabel: "+" },
  { id: "zoom-out", title: t("commands.zoomOut"), accelerator: "CmdOrCtrl+-", keyLabel: "−" },
  { id: "zoom-reset", title: t("commands.zoomReset"), accelerator: "CmdOrCtrl+0", keyLabel: "0" },
  // 번역 안 함: "new window"는 한국어 화면에서도 찾는 영문 별칭이다.
  { id: "new-window", title: t("commands.newWindow"), paletteIcon: "popOut", words: "new window", accelerator: "CmdOrCtrl+Shift+N", keyLabel: "⇧N" },
  { id: "next-attention", title: t("commands.nextToSee"), paletteIcon: "message", keys: ["KeyY"], keyLabel: "Y", words: t("commands.nextToSeeWords") },
  { id: "fleet", title: t("commands.fleet"), paletteIcon: "grid", words: t("commands.fleetWords") },
  { id: "review", title: t("commands.review"), paletteIcon: "diff", keyLabel: "\\", words: t("commands.reviewWords") },
  { id: "graph-actions", title: t("commands.graphActions"), paletteIcon: "branch", keys: ["KeyG"], keyLabel: "G", words: "commit git" },
  { id: "graph", title: t("commands.graph"), paletteIcon: "branch", words: t("commands.graphWords") },
  { id: "kernel", title: t("commands.kernel"), paletteIcon: "bolt", words: t("commands.kernelWords") },
  { id: "issues", title: t("commands.issues"), paletteIcon: "eye", words: t("commands.issuesWords") },
  { id: "browser", title: t("commands.browser"), paletteIcon: "globe", words: t("commands.browserWords") },
  { id: "tunnel", title: t("commands.tunnel"), paletteIcon: "panel", words: t("commands.tunnelWords") },
  { id: "work", title: t("commands.work"), paletteIcon: "briefcase", words: t("commands.workWords") },
  { id: "delegation", title: t("commands.delegation"), paletteIcon: "message", words: "chatgpt" },
  { id: "saved-views", title: t("commands.savedViews"), paletteIcon: "grid", words: t("commands.savedViewsWords") },
  { id: "docs", title: t("commands.docs"), paletteIcon: "book", words: t("commands.docsWords") },
  { id: "skills", title: t("commands.skills"), paletteIcon: "stack", words: "skill" },
  { id: "new-features", title: t("commands.newFeatures"), paletteIcon: "sparkle", words: t("commands.newFeaturesWords") },
  { id: "theme", title: t("commands.theme"), paletteIcon: "sun", words: t("commands.themeWords") },
  { id: "shortcuts", title: t("common.shortcuts"), paletteIcon: "keyboard", words: t("commands.shortcutsWords") },
  { id: "diagnostics", title: t("sidebar.diagnostics"), paletteIcon: "globe", words: t("commands.diagnosticsWords") },
];

/** 팔레트에 보이는 명령의 순서이다. 이전 팔레트와 같은 순서이다. */
export const PALETTE_ORDER: readonly CommandId[] = [
  "new-thread", "fleet", "next-attention", "review", "graph", "graph-actions", "docs", "kernel", "issues", "work", "delegation", "saved-views", "browser", "tunnel", "skills", "terminal", "new-features", "theme", "settings",
];

/** 팔레트에서 글을 쳐야 나오는 명령이다. 처음 목록을 늘리지 않는다. */
export const PALETTE_SEARCHED: readonly CommandId[] = ["shortcuts", "diagnostics", "sidebar", "right-panel", "new-window"];

/** 팔레트와 입력창의 / 명령이 같이 쓰는 찾기이다. `needle` 은 소문자이다. */
export function commandMatches(spec: CommandSpec, needle: string): boolean {
  return spec.id.startsWith(needle) || commandText(spec).toLowerCase().includes(needle);
}

/** 명령을 찾는 글이다: 이름과 다른 말. */
export function commandText(spec: CommandSpec): string {
  return [spec.title, spec.paletteTitle, spec.words].filter(Boolean).join("\n");
}

export function command(id: CommandId): CommandSpec {
  const found = COMMANDS.find((spec) => spec.id === id);
  if (!found) throw new Error(`unknown command ${id}`);
  return found;
}

/**
 * 터미널에 포커스가 있어도 앱이 받는 Ctrl 조합이다. 다른 조합은 셸의 것이다. Ctrl+J 는 셸에서 Enter 와 같다. 터미널을 연 글쇠로
 * 닫으려다 쓰던 명령을 실행하지 않게 한다. 터미널을 여닫는 글쇠가 ⌘J 인 macOS 와, Ctrl+J 로 줄을 바꾸는 Claude Code 의 탭은
 * Ctrl+J 를 그대로 쓴다.
 */
export const shellGivesUp = (code: string, keepsCtrlJ: boolean): boolean => code === "Backquote" || (code === "KeyJ" && !keepsCtrlJ);

/** `Cmd/Ctrl` + 글쇠의 명령이다. 없으면 null 이다. */
export function commandForKey(code: string): CommandId | null {
  return COMMANDS.find((spec) => spec.keys?.includes(code))?.id ?? null;
}
