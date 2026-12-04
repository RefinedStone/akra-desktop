import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { UiCallAnswer, UiCallRequest } from "../../shared/agentUi";

let host: typeof import("./agentUiHost");
let ui: typeof import("../session/uiStore");
let desktop: typeof import("../session/desktopStore");
let settings: typeof import("../session/settingsStore");
let edits: typeof import("../session/unsavedEdits");

beforeAll(async () => {
  vi.stubGlobal("navigator", { userAgent: "agent-ui-test" });
  vi.stubGlobal("window", {
    innerWidth: 1600,
    localStorage: { getItem: () => null, setItem: () => undefined },
    matchMedia: () => ({ matches: false }),
    dispatchEvent: () => true,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
  });
  host = await import("./agentUiHost");
  ui = await import("../session/uiStore");
  desktop = await import("../session/desktopStore");
  settings = await import("../session/settingsStore");
  edits = await import("../session/unsavedEdits");
});

afterAll(() => vi.unstubAllGlobals());

beforeEach(() => {
  settings.useSettings.setState({ agentUi: true });
  ui.useUiStore.setState({ view: "thread", panel: null, overlay: null });
  desktop.useDesktopStore.setState({ openThreadId: "t" });
  host.useAgentUi.setState({ pointer: null, openedPanel: null });
});

// ui_snapshot 과 ui_open 은 바로 답한다. 기다리는 것은 ui_wait 뿐이다 (screenEvents.test.ts).
const call = (tool: UiCallRequest["tool"], args: Record<string, unknown> = {}, threadId = "t"): UiCallAnswer =>
  host.answerUiCall({ callId: "c", threadId, tool, arguments: args }) as UiCallAnswer;

describe("AI screen control calls in the window (plan 36 §5.2)", () => {
  it("answers disabled when the setting is off (main refuses a conversation that the user turned off)", () => {
    settings.useSettings.setState({ agentUi: false });
    expect(call("ui_snapshot").status).toBe("disabled");
    settings.useSettings.setState({ agentUi: true });
    expect(call("ui_snapshot").status).toBe("done");
  });

  it("answers not_visible when this window does not show the conversation", () => {
    expect(call("ui_snapshot", {}, "other").status).toBe("not_visible");
    ui.useUiStore.setState({ view: "home" });
    expect(call("ui_snapshot").status).toBe("not_visible");
  });

  it("reads only the window line", () => {
    ui.useUiStore.setState({ panel: "kernel" });
    expect(call("ui_snapshot")).toEqual({ status: "done", text: "window view=thread thread=t panel=kernel" });
  });

  it("reads a field in chunks only with its surface and only when the window shows its value", () => {
    expect(call("ui_snapshot", { field: "detail" }).status).toBe("denied");
    expect(call("ui_snapshot", { surface: "task-editor", field: "detail", offset: 0 }).status).toBe("denied");
    expect(call("ui_snapshot", { surface: "task-editor", field: "detail", offset: 5 })).toEqual({
      status: "denied", text: expect.stringContaining("revision"),
    });
  });

  it("opens a side panel, marks it, and drops the mark when the user changes the panel", () => {
    expect(call("ui_open", { target: "akra:panel/review" })).toEqual({ status: "done", text: "window view=thread thread=t panel=review" });
    expect(host.useAgentUi.getState().openedPanel).toBe("review");
    ui.openPanel("kernel");
    expect(host.useAgentUi.getState().openedPanel).toBeNull();
  });

  it("says that a position inside a panel is requested, not reached", () => {
    expect(call("ui_open", { target: "akra:review?path=src/main.rs&line=3" }))
      .toEqual({ status: "done", text: "window view=thread thread=t panel=review position=requested" });
  });

  it("asks the user for a thread reference and refuses unknown targets", () => {
    expect(call("ui_open", { target: "akra:thread/other-thread" }).status).toBe("needs_user");
    expect(host.useAgentUi.getState().pointer).toEqual({ fromThread: "t", reference: { kind: "thread", id: "other-thread" } });
    expect(ui.useUiStore.getState().view).toBe("thread");
    expect(desktop.useDesktopStore.getState().openThreadId).toBe("t");
    expect(call("ui_open", { target: "https://example.com" }).status).toBe("denied");
    expect(call("ui_open", { target: "akra:panel/no-such-panel" }).status).toBe("denied");
    expect(ui.useUiStore.getState().panel).toBeNull();
  });

  it("does not switch away from unsaved edits or close a dialog: the user decides with the chip", () => {
    ui.useUiStore.setState({ panel: "work" });
    const release = edits.holdUnsavedEdits();
    try {
      expect(call("ui_open", { target: "akra:panel/review" }).status).toBe("needs_user");
      expect(ui.useUiStore.getState().panel).toBe("work");
      expect(host.useAgentUi.getState().pointer).toEqual({ fromThread: "t", reference: { kind: "panel", id: "review" }, held: "editing" });
      // 같은 패널은 편집을 지우지 않는다.
      expect(call("ui_open", { target: "akra:panel/work" }).status).toBe("done");
    } finally {
      release();
    }
    ui.useUiStore.setState({ overlay: "settings" });
    expect(call("ui_open", { target: "akra:panel/review" }).status).toBe("needs_user");
    expect(ui.useUiStore.getState()).toMatchObject({ panel: "work", overlay: "settings" });
    expect(host.useAgentUi.getState().pointer?.held).toBe("dialog");
    ui.useUiStore.setState({ overlay: null });
    expect(call("ui_open", { target: "akra:panel/review" }).status).toBe("done");
  });

  it("does nothing for a call that arrives after main stopped waiting", () => {
    const late = host.answerUiCall({ callId: "c", threadId: "t", tool: "ui_open", arguments: { target: "akra:panel/review" }, deadline: 1_000 }, 1_001) as UiCallAnswer;
    expect(late.status).toBe("not_visible");
    expect(ui.useUiStore.getState().panel).toBeNull();
    // 채우기도 같은 기한을 지킨다. 칸을 찾기 전에 끝나므로 이 창에 칸이 없어도 not_visible 이다.
    const lateFill = host.answerUiCall({ callId: "c", threadId: "t", tool: "ui_fill", arguments: { field: "task-editor/title", value: "x" }, deadline: 1_000 }, 1_001) as UiCallAnswer;
    expect(lateFill.status).toBe("not_visible");
    expect(call("ui_fill", { field: "task-editor/title", value: "x" }).status).toBe("denied");
  });
});

describe("screen events through ui_wait (plan 36 §5.6)", () => {
  const fakeDocument = { addEventListener: vi.fn(), removeEventListener: vi.fn(), querySelectorAll: () => [] } as unknown as Document;
  const wait = async (args: Record<string, unknown>) =>
    JSON.parse((await host.answerUiCall({ callId: "c", threadId: "t", tool: "ui_wait", arguments: args })).text) as
      { events: { type: string; actor: string; name: string }[]; cursor: number; resync: boolean; watching: boolean };

  it("answers at once and collects nothing outside a turn", async () => {
    ui.openPanel("kernel");
    expect(await wait({ timeout_ms: 10_000 })).toMatchObject({ events: [], watching: false });
  });

  it("collects panel changes with the actor while the turn runs, and drops them when it ends", async () => {
    const events = await import("./screenEvents");
    const stop = events.watchScreen(fakeDocument);
    expect(fakeDocument.addEventListener).toHaveBeenCalledWith("input", expect.any(Function), true);
    const pending = wait({ after: events.uiEvents.read(0).cursor, timeout_ms: 10_000 });
    ui.openPanel("review");
    const first = await pending;
    expect(first.events).toEqual([expect.objectContaining({ type: "panel", actor: "user", name: "review" })]);
    // 모델이 연 패널은 agent 의 사건이다 (ui_open 은 asAgent 안에서 연다).
    expect(call("ui_open", { target: "akra:panel/kernel" }).status).toBe("done");
    const second = await wait({ after: first.cursor, timeout_ms: 0 });
    expect(second.events).toEqual([expect.objectContaining({ type: "panel", actor: "agent", name: "kernel" })]);
    // 모델이 연 커밋 위치는 패널이 가져가 고른 뒤 effect 에서 알린다. 출처는 열기 참조를 따라 온다.
    const viewing = await import("../conversation/viewingLocation");
    const references = await import("../session/akraReferences");
    const x = "0123456789abcdef0123456789abcdef01234567";
    const y = "fedcba9876543210fedcba9876543210fedcba98";
    const at = (commit: string) => ({ kind: "commit" as const, cwd: "/w", commit });
    expect(call("ui_open", { target: `akra:commit/${x.slice(0, 12)}` }).status).toBe("done");
    // 패널이 가져가기 전에 사용자가 먼저 고른 위치는 사용자의 것이다 (사용자 선행 경합).
    viewing.useViewingStore.setState({ graph: at(y) });
    expect(references.takePendingReference("commit")).toEqual({ kind: "commit", sha: x.slice(0, 12) });
    viewing.useViewingStore.setState({ graph: at(x) });
    viewing.useViewingStore.setState({ graph: at(y) });
    // 사람이 누른 답변 버튼의 위치는 사람의 것이다.
    expect(references.openAkraReference({ kind: "commit", sha: x })).toBe(true);
    references.takePendingReference("commit");
    viewing.useViewingStore.setState({ graph: at(x) });
    const selections = (await wait({ after: second.cursor, timeout_ms: 0 })).events.filter((event) => event.type === "selection");
    expect(selections.map((event) => event.actor)).toEqual(["user", "agent", "user", "user"]);
    stop();
    expect(fakeDocument.removeEventListener).toHaveBeenCalledWith("input", expect.any(Function), true);
    const after = await wait({ after: second.cursor, timeout_ms: 10_000 });
    expect(after).toMatchObject({ events: [], watching: false });
    ui.openPanel("review");
    expect((await wait({ after: second.cursor, timeout_ms: 0 })).events).toEqual([]);
  });

  it("does not let a pending ui_wait read another turn's events during a synchronous switch", async () => {
    const events = await import("./screenEvents");
    const stop = events.watchScreen(fakeDocument);
    const pending = wait({ after: events.uiEvents.read(0).cursor, timeout_ms: 10_000 });
    stop();
    const stopNext = events.watchScreen(fakeDocument);
    try {
      ui.openPanel("review");
      expect(await pending).toMatchObject({ events: [], resync: true, watching: false });
      expect((await wait({ after: 0, timeout_ms: 0 })).events).toContainEqual(expect.objectContaining({ name: "review" }));
    } finally { stopNext(); }
  });

  it("rechecks the thread and setting before returning a pending wait's events", async () => {
    const events = await import("./screenEvents");
    const stop = events.watchScreen(fakeDocument);
    const pending = () => host.answerUiCall({ callId: "c", threadId: "t", tool: "ui_wait",
      arguments: { after: events.uiEvents.read(0).cursor, timeout_ms: 10_000 } });
    try {
      const switching = pending();
      desktop.useDesktopStore.setState({ openThreadId: "other" });
      ui.openPanel("review");
      expect(await switching).toMatchObject({ status: "not_visible" });
      desktop.useDesktopStore.setState({ openThreadId: "t" });
      const stopNext = events.watchScreen(fakeDocument);
      try {
        const disabling = pending();
        settings.useSettings.setState({ agentUi: false });
        ui.openPanel("kernel");
        expect(await disabling).toMatchObject({ status: "disabled" });
      } finally { stopNext(); }
    } finally { stop(); }
  });

  it("invalidates the watch on A-B-A, even before an effect cleans it up", async () => {
    const events = await import("./screenEvents");
    const stop = events.watchScreen(fakeDocument);
    try {
      const cursor = events.uiEvents.read(0).cursor;
      const pending = wait({ after: cursor, timeout_ms: 10_000 });
      desktop.useDesktopStore.getState().setOpenThread("other");
      ui.openPanel("review");
      desktop.useDesktopStore.getState().setOpenThread("t");
      expect(await pending).toMatchObject({ events: [], resync: true, watching: false });
      expect((await wait({ after: cursor, timeout_ms: 0 })).events).toEqual([]);
      const stopNext = events.watchScreen(fakeDocument);
      try {
        ui.openPanel("kernel");
        expect((await wait({ after: cursor, timeout_ms: 0 })).events).toEqual([
          expect.objectContaining({ name: "kernel" }),
        ]);
      } finally { stopNext(); }
    } finally { stop(); }
  });

  it("invalidates pending waits for setting, view and turn ABA without effect cleanup", async () => {
    const events = await import("./screenEvents");
    const turn = (id: string) => ({ id, status: "inProgress" as const, errorMessage: null, items: [], diff: null, plan: null, startedAt: null, durationMs: null });
    const transcript = (id: string) => ({ threadId: "t", title: "", cwd: "", status: null, turns: [turn(id)], olderTurnsCursor: null, tokenUsage: null });
    desktop.useDesktopStore.setState({ transcript: transcript("turn-a") });
    const switches = [
      () => { settings.useSettings.setState({ agentUi: false }); ui.openPanel("review"); settings.useSettings.setState({ agentUi: true }); },
      () => { ui.useUiStore.setState({ view: "home" }); ui.openPanel("review"); ui.useUiStore.setState({ view: "thread" }); },
      () => { desktop.useDesktopStore.setState({ transcript: transcript("turn-b") }); ui.openPanel("review"); desktop.useDesktopStore.setState({ transcript: transcript("turn-a") }); },
    ];
    try {
      for (const change of switches) {
        const stop = events.watchScreen(fakeDocument);
        try {
          const cursor = events.uiEvents.read(0).cursor;
          const pending = wait({ after: cursor, timeout_ms: 10_000 });
          change();
          expect(await pending).toMatchObject({ events: [], resync: true, watching: false });
          expect((await wait({ after: cursor, timeout_ms: 0 })).events).toEqual([]);
        } finally { stop(); }
      }
    } finally { desktop.useDesktopStore.setState({ transcript: null }); }
  });

  it("reports the value the user typed even when the same field shows another task before the debounce ends", async () => {
    vi.useFakeTimers();
    const events = await import("./screenEvents");
    const listeners = new Map<string, (event: Event) => void>();
    const surface = { getAttribute: (name: string) => name === "data-agent-surface" ? "task-editor" : null };
    const title = {
      tagName: "INPUT", type: "text", value: "", labels: null, placeholder: "",
      getAttribute: (name: string) => name === "data-agent-field" ? "title" : null,
      closest: (selector: string) => selector === "[data-agent-surface]" ? surface : null,
      matches: () => false,
      contains: (node: unknown) => node === title,
    };
    const doc = {
      addEventListener: (type: string, listener: (event: Event) => void) => listeners.set(type, listener),
      removeEventListener: () => undefined,
      querySelectorAll: () => [title],
    } as unknown as Document;
    const stop = events.watchScreen(doc);
    try {
      const start = events.uiEvents.read(0).cursor;
      title.value = "작업 A 제목";
      listeners.get("input")!({ target: title } as unknown as Event);
      // "기존 작업 열기" 가 같은 칸에 작업 B 를 넣는다. 프로그램의 값 변경에는 input 사건이 없다.
      title.value = "작업 B 제목";
      await vi.advanceTimersByTimeAsync(300);
      expect(events.uiEvents.read(start).events.filter((event) => event.type === "field_changed"))
        .toEqual([expect.objectContaining({ name: "task-editor/title", actor: "user", value: "작업 A 제목" })]);
      const cursor = events.uiEvents.read(0).cursor;
      title.value = "old-turn";
      listeners.get("input")!({ target: title } as unknown as Event);
      desktop.useDesktopStore.setState({ openThreadId: "other" });
      desktop.useDesktopStore.setState({ openThreadId: "t" });
      await vi.advanceTimersByTimeAsync(300);
      expect(events.uiEvents.read(cursor).events).toEqual([]);
    } finally {
      stop();
      vi.useRealTimers();
    }
  });
});
