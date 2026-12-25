import { afterAll, describe, expect, it, vi } from "vitest";

describe("going to the composer", () => {
  afterAll(() => vi.unstubAllGlobals());

  it("uncovers the conversation, and does not open a changes panel that the person put away", async () => {
    const focus = vi.fn();
    // 화면 저장소는 시작할 때 창의 저장소를 읽는다.
    vi.stubGlobal("navigator", { userAgent: "add-to-draft-test" });
    vi.stubGlobal("window", { localStorage: { getItem: () => null, setItem: () => undefined }, matchMedia: () => ({ matches: false }) });
    vi.stubGlobal("requestAnimationFrame", (draw: () => void) => draw());
    vi.stubGlobal("document", { querySelector: () => ({ focus }) });
    const { useUiStore } = await import("../session/uiStore");
    const { focusComposer } = await import("./addToDraft");
    for (const [panel, before, after] of [["review", "auto", "split"], ["review", "conversation", "conversation"], ["graph", "auto", "auto"]] as const) {
      useUiStore.setState({ panel, reviewLayout: before });
      focusComposer();
      expect(useUiStore.getState().reviewLayout).toBe(after);
    }
    expect(focus).toHaveBeenCalledTimes(3);
    focusComposer(() => false);
    expect(focus).toHaveBeenCalledTimes(3);
  });
});
