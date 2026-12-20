import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

let ui: typeof import("../session/uiStore");
let holdDraft: typeof import("./holdDraft").holdDraft;
const setDraft = (key: string, text: string) => ui.setDraft(key, text);

beforeAll(async () => {
  // 화면 저장소는 시작할 때 창의 저장소를 읽는다. 시험은 빈 저장소를 준다.
  vi.stubGlobal("navigator", { userAgent: "hold-draft-test" });
  vi.stubGlobal("window", { localStorage: { getItem: () => null, setItem: () => undefined }, matchMedia: () => ({ matches: false }) });
  ui = await import("../session/uiStore");
  ({ holdDraft } = await import("./holdDraft"));
});
afterAll(() => vi.unstubAllGlobals());

describe("a held draft (plan 45 dot send)", () => {
  it("clears only the draft that was sent, not text written while waiting", () => {
    const clear = vi.fn(() => setDraft("dot", ""));
    setDraft("dot", "A");
    holdDraft("dot", clear)();
    expect(clear).toHaveBeenCalledOnce();
    setDraft("dot", "A");
    const sent = holdDraft("dot", clear);
    setDraft("dot", "B");
    sent();
    expect(ui.useUiStore.getState().drafts.dot).toBe("B");
    // 같은 글로 되돌아온 새 초안도 지우지 않는다.
    setDraft("dot", "A");
    sent();
    expect(ui.useUiStore.getState().drafts.dot).toBe("A");
    expect(clear).toHaveBeenCalledOnce();
  });
});
