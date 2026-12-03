import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

let references: typeof import("./akraReferences");
let ui: typeof import("./uiStore");
const dispatched: string[] = [];

beforeAll(async () => {
  vi.stubGlobal("navigator", { userAgent: "akra-reference-test" });
  vi.stubGlobal("window", {
    localStorage: { getItem: () => null },
    matchMedia: () => ({ matches: false }),
    innerWidth: 1600,
    dispatchEvent: (event: Event) => { dispatched.push(event.type); return true; },
  });
  ui = await import("./uiStore");
  references = await import("./akraReferences");
});

afterAll(() => {
  vi.unstubAllGlobals();
});

describe("opening akra: references", () => {
  it("opens a known panel and refuses an unknown one", () => {
    expect(references.openAkraReference({ kind: "panel", id: "graph" })).toBe(true);
    expect(ui.useUiStore.getState().panel).toBe("graph");
    expect(references.openAkraReference({ kind: "panel", id: "no-such-panel" })).toBe(false);
    expect(ui.useUiStore.getState().panel).toBe("graph");
  });

  it("never opens a thread: the person changes the main view", () => {
    expect(references.openAkraReference({ kind: "thread", id: "thread-a" })).toBe(false);
  });

  it("opens the owning panel and hands the location to it once", () => {
    expect(references.openAkraReference({ kind: "review", path: "src/a.ts", line: 3 })).toBe(true);
    expect(ui.useUiStore.getState().panel).toBe("review");
    expect(dispatched.at(-1)).toBe("akra:reference-pending");
    expect(references.takePendingReference("commit")).toBeNull();
    expect(references.takePendingReference("review")).toEqual({ kind: "review", path: "src/a.ts", line: 3 });
    expect(references.takePendingReference("review")).toBeNull();
  });

  it("drops a location that no panel took in time", () => {
    references.openAkraReference({ kind: "task", id: "task-2" });
    expect(ui.useUiStore.getState().panel).toBe("kernel");
    expect(references.takePendingReference("task", Date.now() + 60_000)).toBeNull();
  });
});
