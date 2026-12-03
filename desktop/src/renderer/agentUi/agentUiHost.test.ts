import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { UiCallRequest } from "../../shared/agentUi";

let host: typeof import("./agentUiHost");
let ui: typeof import("../session/uiStore");
let desktop: typeof import("../session/desktopStore");
let settings: typeof import("../session/settingsStore");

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
});

afterAll(() => vi.unstubAllGlobals());

beforeEach(() => {
  settings.useSettings.setState({ agentUi: true });
  ui.useUiStore.setState({ view: "thread", panel: null });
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
    expect(host.useAgentUi.getState().pointer).toEqual({ fromThread: "t", threadId: "other-thread" });
    expect(ui.useUiStore.getState().view).toBe("thread");
    expect(desktop.useDesktopStore.getState().openThreadId).toBe("t");
    expect(call("ui_open", { target: "https://example.com" }).status).toBe("denied");
    expect(call("ui_open", { target: "akra:panel/no-such-panel" }).status).toBe("denied");
    expect(ui.useUiStore.getState().panel).toBeNull();
  });
});
