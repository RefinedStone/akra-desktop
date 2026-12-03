import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { UiCallRequest } from "../../shared/agentUi";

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

const call = (tool: UiCallRequest["tool"], args: Record<string, unknown> = {}, threadId = "t"): ReturnType<typeof host.answerUiCall> =>
  host.answerUiCall({ callId: "c", threadId, tool, arguments: args });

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
    const late = host.answerUiCall({ callId: "c", threadId: "t", tool: "ui_open", arguments: { target: "akra:panel/review" }, deadline: 1_000 }, 1_001);
    expect(late.status).toBe("not_visible");
    expect(ui.useUiStore.getState().panel).toBeNull();
    // 채우기도 같은 기한을 지킨다. 칸을 찾기 전에 끝나므로 이 창에 칸이 없어도 not_visible 이다.
    const lateFill = host.answerUiCall({ callId: "c", threadId: "t", tool: "ui_fill", arguments: { field: "task-editor/title", value: "x" }, deadline: 1_000 }, 1_001);
    expect(lateFill.status).toBe("not_visible");
    expect(call("ui_fill", { field: "task-editor/title", value: "x" }).status).toBe("denied");
  });
});
