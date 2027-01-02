// 기본 데스크톱 동작의 계산이다 (plan 26 U1): 확대 단계, 창 자리 복원, 오른쪽 클릭 메뉴, 이동 기록, 찾기,
// 입력창 글쇠, 알림 판정.
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

import { contextMenuItems, type ContextTarget } from "../src/main/contextMenuItems";
import { loadWindowState, parseWindowState, saveWindowState, visibleBounds } from "../src/main/windowState";
import type { PendingApproval } from "../src/renderer/conversation/approvals";
import { addPrompt, isNewLineKey, isReserveKey, isSendKey, recallCursor } from "../src/renderer/conversation/composerKeys";
import { findTurns, findWork, foundLine, matchOffsets, matchRanges } from "../src/renderer/conversation/find";
import type { TurnView } from "../src/renderer/conversation/transcript";
import { attentionEvents } from "../src/renderer/session/attention";
import type { DesktopState } from "../src/renderer/session/desktopStore";
import { INITIAL_NAV, type NavEntry, pushNav, stepNav } from "../src/renderer/session/navHistory";
import { agentAnswerMessage } from "../src/shared/agentAnswer";
import { isZoomScope, nextZoom, parseZoomFactors, stepZoomFactors, validZoom } from "../src/shared/zoom";

describe("zoom", () => {
  it("steps through the fixed factors and stops at both ends", () => {
    expect(nextZoom(1, "in")).toBe(1.1);
    expect(nextZoom(1.1, "out")).toBe(1);
    expect(nextZoom(2, "in")).toBe(2);
    expect(nextZoom(0.5, "out")).toBe(0.5);
    expect(nextZoom(1.75, "reset")).toBe(1);
    // 단계 사이의 값은 가까운 다음 단계로 간다.
    expect(nextZoom(1.2, "in")).toBe(1.25);
    expect(nextZoom(1.2, "out")).toBe(1.1);
  });

  it("replaces a stored value that is not a usable factor", () => {
    expect(validZoom("big")).toBe(1);
    expect(validZoom(Number.NaN)).toBe(1);
    expect(validZoom(9)).toBe(2);
    expect(validZoom(0.1)).toBe(0.5);
  });

  it("changes one scope and leaves every other scope as it is", () => {
    let factors = stepZoomFactors({ sidebar: 1.25 }, "thread", "in");
    expect(factors).toEqual({ sidebar: 1.25, thread: 1.1 });
    factors = stepZoomFactors(factors, "panel:review", "in");
    expect(factors).toEqual({ sidebar: 1.25, thread: 1.1, "panel:review": 1.1 });
    // 100% 로 돌아온 영역은 지운다.
    expect(stepZoomFactors(factors, "thread", "reset")).toEqual({ sidebar: 1.25, "panel:review": 1.1 });
  });

  it("accepts only known scopes and panel ids", () => {
    expect(isZoomScope("thread")).toBe(true);
    expect(isZoomScope("panel:akra.tech-blog")).toBe(true);
    expect(isZoomScope("panel:")).toBe(false);
    expect(isZoomScope("panel:../x")).toBe(false);
    expect(isZoomScope("body")).toBe(false);
    expect(isZoomScope(1)).toBe(false);
  });

  it("moves an old single factor to the body views once and keeps the shell at 100%", () => {
    expect(parseZoomFactors(undefined, 1.75)).toEqual({ home: 1.75, fleet: 1.75, thread: 1.75, remote: 1.75 });
    expect(parseZoomFactors(undefined, 1)).toEqual({});
    // 새 형식이 있으면 옛 값은 보지 않는다: 다시 옮기지 않는다.
    expect(parseZoomFactors({ thread: 1.25 }, 1.75)).toEqual({ thread: 1.25 });
    // 모르는 영역, 숫자가 아닌 값, 100% 는 버린다. 범위 밖은 끝 단계로 줄인다.
    expect(parseZoomFactors({ thread: "x", nope: 1.5, sidebar: 1, terminal: 9 }, undefined)).toEqual({ terminal: 2 });
    expect(parseZoomFactors([1.5], 1.5)).toEqual({ home: 1.5, fleet: 1.5, thread: 1.5, remote: 1.5 });
  });
});

describe("window state", () => {
  const screenArea = { x: 0, y: 0, width: 1440, height: 900 };

  it("keeps bounds that a display shows and drops bounds that are off screen", () => {
    const bounds = { x: 100, y: 80, width: 1200, height: 700 };
    expect(visibleBounds(bounds, [screenArea])).toEqual(bounds);
    // 뺀 두 번째 화면에 있던 창이다.
    expect(visibleBounds({ ...bounds, x: 2000 }, [screenArea])).toBeNull();
    // 제목 막대가 화면 위로 나갔다.
    expect(visibleBounds({ ...bounds, y: -300 }, [screenArea])).toBeNull();
    expect(visibleBounds({ ...bounds, x: 2000 }, [screenArea, { x: 1440, y: 0, width: 1920, height: 1080 }])).not.toBeNull();
    expect(visibleBounds(null, [screenArea])).toBeNull();
  });

  it("moves and shrinks a window that a smaller display shows only partly", () => {
    const small = { x: 0, y: 0, width: 1280, height: 672 };
    // 큰 화면에서 쓰던 창이다. 아래쪽의 입력창이 화면 밖에 남지 않는다.
    expect(visibleBounds({ x: 300, y: 100, width: 1200, height: 900 }, [small])).toEqual({ x: 80, y: 0, width: 1200, height: 672 });
    expect(visibleBounds({ x: -200, y: 40, width: 900, height: 600 }, [small])).toEqual({ x: 0, y: 40, width: 900, height: 600 });
    // 화면 끝에 붙인 창의 보이지 않는 테두리와, 두 화면에 걸친 창은 그대로 둔다.
    const snapped = { x: -7, y: 0, width: 654, height: 679 };
    expect(visibleBounds(snapped, [small])).toEqual(snapped);
    const spanning = { x: 900, y: 20, width: 1000, height: 640 };
    expect(visibleBounds(spanning, [small, { x: 1280, y: 0, width: 1920, height: 1032 }])).toEqual(spanning);
    // 양옆의 큰 화면에는 보여도 가운데의 작은 화면에서 아래가 잘리면 옮긴다.
    const [left, middle, right] = [{ x: 0, y: 0, width: 1280, height: 1032 }, { x: 1280, y: 0, width: 1280, height: 672 }, { x: 2560, y: 0, width: 1280, height: 1032 }];
    expect(visibleBounds({ x: 1000, y: 100, width: 1800, height: 900 }, [left, middle, right])).toEqual({ x: 1280, y: 0, width: 1280, height: 672 });
    // 두 번째 화면 아래로 나간 창은 많이 겹친 그 화면에 맞춘다.
    expect(visibleBounds({ x: 1200, y: 400, width: 1200, height: 800 }, [small, { x: 1280, y: 0, width: 1920, height: 1032 }])).toEqual({ x: 1280, y: 232, width: 1200, height: 800 });
  });

  it("validates the file and survives a missing or broken file", () => {
    expect(parseWindowState({ zooms: { thread: 1.25 }, bounds: { x: 1, y: 2, width: 900.4, height: 600 }, maximized: true })).toEqual({
      zooms: { thread: 1.25 },
      bounds: { x: 1, y: 2, width: 900, height: 600 },
      maximized: true,
    });
    expect(parseWindowState({ zoom: "x", bounds: { x: 1, y: 2, width: 10, height: 10 } })).toEqual({ zooms: {}, bounds: null, maximized: false });
    const directory = mkdtempSync(join(tmpdir(), "akra-window-state-"));
    try {
      const path = join(directory, "window-state.json");
      expect(loadWindowState(path).zooms).toEqual({});
      writeFileSync(path, "{broken");
      expect(loadWindowState(path).bounds).toBeNull();
      saveWindowState(path, { zooms: { thread: 1.5, sidebar: 0.9 }, bounds: { x: 0, y: 0, width: 1000, height: 700 }, maximized: false });
      expect(loadWindowState(path)).toEqual({ zooms: { thread: 1.5, sidebar: 0.9 }, bounds: { x: 0, y: 0, width: 1000, height: 700 }, maximized: false });
      // 옛 판의 파일이다. 본문만 175% 로 옮기고, 저장하면 새 형식만 남는다.
      writeFileSync(path, JSON.stringify({ zoom: 1.75, bounds: null, maximized: false }));
      const migrated = loadWindowState(path);
      expect(migrated.zooms).toEqual({ home: 1.75, fleet: 1.75, thread: 1.75, remote: 1.75 });
      saveWindowState(path, migrated);
      expect(JSON.parse(readFileSync(path, "utf8"))).toEqual({ zooms: migrated.zooms, bounds: null, maximized: false });
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });
});

describe("context menu", () => {
  const target = (fields: Partial<ContextTarget>): ContextTarget => ({
    isEditable: false,
    selectionText: "",
    linkURL: "",
    hasImageContents: false,
    misspelledWord: "",
    dictionarySuggestions: [],
    editFlags: { canCut: false, canCopy: false, canPaste: true, canSelectAll: true },
    ...fields,
  });
  const names = (fields: Partial<ContextTarget>) => contextMenuItems(target(fields)).map((item) => (item.kind === "edit" ? item.role : item.kind));

  it("shows nothing on plain content and copy on a selection", () => {
    expect(names({})).toEqual([]);
    expect(names({ selectionText: "  " })).toEqual([]);
    expect(names({ selectionText: "글" })).toEqual(["copy"]);
  });

  it("shows the edit commands, spelling suggestions and link copy in an input", () => {
    expect(names({ isEditable: true })).toEqual(["cut", "copy", "paste", "pasteAndMatchStyle", "separator", "selectAll"]);
    expect(names({ isEditable: true, misspelledWord: "teh", dictionarySuggestions: ["the", "ten"] }).slice(0, 4)).toEqual(["suggestion", "suggestion", "learn", "separator"]);
    expect(names({ linkURL: "https://example.com" })).toEqual(["copyLink"]);
    expect(names({ linkURL: "https://example.com", selectionText: "글" })).toEqual(["copyLink", "separator", "copy"]);
    expect(names({ hasImageContents: true })).toEqual(["copyImage"]);
    const cut = contextMenuItems(target({ isEditable: true })).find((item) => item.kind === "edit" && item.role === "cut");
    expect(cut).toMatchObject({ enabled: false });
  });
});

describe("navigation history", () => {
  const thread = (threadId: string): NavEntry => ({ view: "thread", threadId });
  const all = () => true;

  it("records visits, drops the forward entries after a new visit, and ignores a repeat", () => {
    let nav = pushNav(pushNav(INITIAL_NAV, thread("a")), thread("b"));
    expect(pushNav(nav, thread("b"))).toBe(nav);
    nav = stepNav(nav, -1, all) ?? nav;
    expect(nav.entries[nav.index]).toEqual(thread("a"));
    expect(stepNav(nav, 1, all)?.index).toBe(2);
    nav = pushNav(nav, { view: "fleet" });
    expect(nav.entries).toEqual([{ view: "home" }, thread("a"), { view: "fleet" }]);
    expect(stepNav(nav, 1, all)).toBeNull();
  });

  it("skips a deleted thread and an entry that equals the current one", () => {
    const nav = [thread("a"), thread("gone"), thread("a"), { view: "fleet" } as NavEntry].reduce(pushNav, INITIAL_NAV);
    const exists = (entry: NavEntry) => !(entry.view === "thread" && entry.threadId === "gone");
    const back = stepNav(nav, -1, exists);
    expect(back?.index).toBe(3);
    // `a` 에서 뒤로 가면 지워진 스레드와 같은 `a` 를 건너뛰어 home 으로 간다.
    expect(back && stepNav(back, -1, exists)?.index).toBe(0);
    expect(stepNav(INITIAL_NAV, -1, all)).toBeNull();
  });
});

describe("find in conversation", () => {
  const turn = (items: unknown[]) => ({ items }) as unknown as TurnView;
  const turns = [
    turn([{ type: "userMessage", id: "u", content: [{ type: "text", text: "Zoom 을 고쳐줘" }] }]),
    turn([{ type: "commandExecution", id: "c", command: "zoom", aggregatedOutput: "zoom" }]),
    turn([{ type: "agentMessage", id: "a", text: "확대(zoom) 값을 저장했습니다" }]),
  ];

  it("finds the turns whose user or agent text has the query, ignoring case", () => {
    expect(findTurns(turns, "ZOOM")).toEqual([0, 2]);
    expect(findTurns(turns, "  ")).toEqual([]);
    expect(findTurns(turns, "없는 글")).toEqual([]);
  });

  it("finds the words on the screen across bold text, code, links, and line breaks, but not across blocks", () => {
    const answer = turn([{ type: "agentMessage", id: "a", text: "**Read** `status()` in [the panel](a.ts)\nand stop.\n\nNext *item*\n\nSee ![the chart](https://example.com/x.png) and ![](C:/out/shot.png)" }]);
    expect(["read status() in the panel and stop.", "NEXT ITEM", "see the chart and shot.png", "stop. next", "](a.ts)", "**"].map((query) => findTurns([answer], query).length)).toEqual([1, 1, 1, 0, 0, 0]);
  });

  it("finds a card answer by the words on the screen, not by its JSON", () => {
    const answer = agentAnswerMessage({ kind: "ask", id: "a-1", values: { confirm: true } });
    const answered = [turn([{ type: "userMessage", id: "u", clientId: null, content: [{ type: "text", text: answer, text_elements: [] }] }])];
    expect(findTurns(answered, "confirm: 예")).toEqual([0]);
    expect(findTurns(answered, "akra_answer")).toEqual([]);
  });

  it("finds a command, a changed file, and a tool in the work steps, but not their output or a question card", () => {
    const work = turn([
      { type: "commandExecution", id: "c", command: "cd /work\nnpm run Build:all", cwd: "/work", processId: null, source: "agent", status: "completed", commandActions: [], aggregatedOutput: "secret output", exitCode: 0, durationMs: 1 },
      { type: "fileChange", id: "f", status: "completed", changes: [{ path: "/work/src/panel.tsx", kind: { type: "update", move_path: null }, diff: "+added line" }] },
      { type: "mcpToolCall", id: "m", server: "tracker", tool: "search_issues", status: "completed", arguments: {}, result: null, error: null, durationMs: 1 },
    ] as unknown as TurnView["items"]);
    expect(["build:all", "panel.tsx", "search_issues"].map((query) => findWork([work], query))).toEqual([[0], [0], [0]]);
    expect(["secret output", "added line", " "].map((query) => findWork([work], query))).toEqual([[], [], []]);
    expect(findTurns([work], "build:all")).toEqual([]);
  });

  it("finds a file that the line of a big change cuts off, and shows its path", () => {
    const files = [...Array.from({ length: 12 }, (_, index) => `C:\\work\\src\\screens\\panel${index}.tsx`), "C:\\work\\src\\deep\\Needle.ts"];
    const change = { type: "fileChange", id: "f", status: "completed", changes: files.map((path, index) => ({ path, kind: { type: "update", move_path: index === 0 ? "C:\\work\\src\\moved.tsx" : null }, diff: "" })) };
    const step = change as unknown as Parameters<typeof foundLine>[0];
    expect(["needle.ts", "src/deep/needle", "src\\deep\\needle", "moved.tsx", "missing.ts"].map((query) => findWork([turn([change])], query).length)).toEqual([1, 1, 1, 1, 0]);
    expect(foundLine(step, "needle.ts")).toBe("C:/work/src/deep/Needle.ts");
    expect(foundLine(step, "src\\deep")).toBe("C:\\work\\src\\deep\\Needle.ts");
    expect(foundLine({ ...step, changes: change.changes.slice(1, 3) } as typeof step, "panel1")).toBe("screens/panel1.tsx, screens/panel2.tsx");
  });

  it("lists every start offset without overlap", () => {
    expect(matchOffsets("aaaa", "aa")).toEqual([0, 2]);
    expect(matchOffsets("abc", "")).toEqual([]);
  });
});

describe("composer keys", () => {
  const key = (fields: Record<string, unknown> = {}) => ({ key: "Enter", altKey: false, shiftKey: false, ctrlKey: false, metaKey: false, keyCode: 13, nativeEvent: { isComposing: false }, ...fields });

  it("does not send on the Enter that ends an IME composition", () => {
    expect(isSendKey(key(), "enter")).toBe(true);
    expect(isSendKey(key({ nativeEvent: { isComposing: true } }), "enter")).toBe(false);
    expect(isSendKey(key({ keyCode: 229 }), "enter")).toBe(false);
  });

  it("gives each Enter one meaning for both send keys", () => {
    const meaning = (sendKey: "enter" | "mod-enter", fields = {}) =>
      [isSendKey(key(fields), sendKey) && "send", isReserveKey(key(fields), sendKey) && "reserve", isNewLineKey(key(fields), sendKey) && "line"].filter(Boolean).join();
    const presses = [{}, { shiftKey: true }, { ctrlKey: true }, { metaKey: true }, { ctrlKey: true, shiftKey: true }, { altKey: true }, { ctrlKey: true, altKey: true }];
    expect(presses.map((fields) => meaning("enter", fields))).toEqual(["send", "line", "reserve", "reserve", "", "", ""]);
    expect(presses.map((fields) => meaning("mod-enter", fields))).toEqual(["line", "line", "send", "send", "reserve", "", ""]);
  });

  it("walks the sent prompts from the newest to the oldest and back to an empty input", () => {
    expect(recallCursor(0, null, "older")).toBeNull();
    expect(recallCursor(3, null, "older")).toBe(2);
    expect(recallCursor(3, 2, "older")).toBe(1);
    expect(recallCursor(3, 0, "older")).toBe(0);
    expect(recallCursor(3, 1, "newer")).toBe(2);
    expect(recallCursor(3, 2, "newer")).toBeNull();
    expect(addPrompt(["a"], "a")).toEqual(["a"]);
    expect(addPrompt(["a"], " ")).toEqual(["a"]);
    expect(addPrompt(Array.from({ length: 50 }, (_, index) => `p${index}`), "new")).toHaveLength(50);
  });
});

describe("attention events", () => {
  type Source = Parameters<typeof attentionEvents>[0];
  const connected = { phase: "connected", endpoint: "" } as DesktopState["connection"];
  const state = (fields: Partial<Source>): Source => ({ connection: connected, activeThreadIds: [], activeRefills: 0, pendingApprovals: [], questionIds: {}, folders: [], ...fields });
  const approval = (requestId: number, threadId: string) => ({ requestId, threadId, kind: "command" }) as unknown as PendingApproval;

  it("reports a finished turn, a failed turn and a new approval request", () => {
    const failedFolder = [{ cwd: "/w", threads: [{ id: "b", title: "B", updatedAt: 0, branch: null, failed: true }] }];
    expect(attentionEvents(state({ activeThreadIds: ["a", "b", "c"] }), state({ activeThreadIds: ["c"], folders: failedFolder }))).toEqual([
      { kind: "finished", threadId: "a" },
      { kind: "failed", threadId: "b" },
    ]);
    expect(attentionEvents(state({ pendingApprovals: [approval(1, "a")] }), state({ pendingApprovals: [approval(1, "a"), approval(2, "b")] }))).toEqual([{ kind: "approval", threadId: "b" }]);
    expect(attentionEvents(state({}), state({ pendingApprovals: [{ ...approval(3, "c"), kind: "userInput" }] }))).toEqual([{ kind: "question", threadId: "c" }]);
  });

  it("reports each question once, also in a thread that already has one", () => {
    const asked = state({ questionIds: { a: ["ask-1"] } });
    expect(attentionEvents(state({}), asked)).toEqual([{ kind: "question", threadId: "a" }]);
    expect(attentionEvents(asked, state({ questionIds: { a: ["ask-1", "ask-2"] } }))).toEqual([{ kind: "question", threadId: "a" }]);
    expect(attentionEvents(asked, state({ questionIds: { a: [] } }))).toEqual([]);
  });

  it("stays silent while the connection is not up on both sides", () => {
    const disconnected = { phase: "disconnected", endpoint: "" } as DesktopState["connection"];
    expect(attentionEvents(state({ activeThreadIds: ["a"] }), state({ connection: disconnected }))).toEqual([]);
    expect(attentionEvents(state({ connection: disconnected, activeThreadIds: ["a"] }), state({}))).toEqual([]);
    // 다시 붙은 뒤 목록을 통째로 다시 채웠다.
    expect(attentionEvents(state({ activeThreadIds: ["a"] }), state({ activeRefills: 1 }))).toEqual([]);
  });
});

describe("original-text search ranges", () => {
  it("maps case expansions before and inside the match to original UTF-16 offsets", () => {
    expect(matchRanges("İstanbul", "bul")).toEqual([{ start: 5, end: 8 }]);
    expect(matchRanges("İstanbul", "i\u0307s")).toEqual([{ start: 0, end: 2 }]);
    expect(matchRanges("İİ", "i\u0307")).toEqual([{ start: 0, end: 1 }, { start: 1, end: 2 }]);
  });

  it("preserves surrogate pairs and context-sensitive lowercasing", () => {
    expect(matchRanges("😀İstanbul 한글", "bul")).toEqual([{ start: 7, end: 10 }]);
    expect(matchRanges("ΟΣ", "ος")).toEqual([{ start: 0, end: 2 }]);
    expect(matchRanges("İstanbul", "")).toEqual([]);
  });
});
