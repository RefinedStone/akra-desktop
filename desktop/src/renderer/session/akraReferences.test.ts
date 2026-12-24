import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { askConfirm } from "../design/askConfirm";
import { holdUnsavedEdits } from "./unsavedEdits";

vi.mock("../design/askConfirm", () => ({ askConfirm: vi.fn() }));

let references: typeof import("./akraReferences");
let ui: typeof import("./uiStore");
let desktop: typeof import("./desktopStore");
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
  desktop = await import("./desktopStore");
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

  it("keeps a location to the conversation that made it", () => {
    desktop.useDesktopStore.setState({ openThreadId: "thread-a" });
    references.openAkraReference({ kind: "commit", sha: "a".repeat(40) });
    // 다른 저장소의 대화로 바꾸면 버린다. 그 대화의 그래프가 가져가지 않는다.
    desktop.useDesktopStore.setState({ openThreadId: "thread-b" });
    expect(references.takePendingReference("commit")).toBeNull();
    desktop.useDesktopStore.setState({ openThreadId: "thread-a" });
    expect(references.takePendingReference("commit")).toBeNull();
    references.openAkraReference({ kind: "commit", sha: "b".repeat(40) });
    expect(references.takePendingReference("commit")).toEqual({ kind: "commit", sha: "b".repeat(40) });
  });

  it("drops a location that no panel took in time", () => {
    references.openAkraReference({ kind: "task", id: "task-2" });
    expect(ui.useUiStore.getState().panel).toBe("kernel");
    expect(references.takePendingReference("task", Date.now() + 60_000)).toBeNull();
  });
});

describe("the origin of an opened location (plan 36 AU7)", () => {
  const sha = "0123456789abcdef0123456789abcdef01234567";
  const at = (commit: string) => ({ kind: "commit" as const, cwd: "/w", commit });

  it("marks only the location that the panel takes from a model request", () => {
    desktop.useDesktopStore.setState({ openThreadId: "t" });
    references.openAkraReference({ kind: "commit", sha: sha.slice(0, 7) }, "agent");
    // 가져가기 전에는 표시가 없다: 그사이 사용자가 고른 위치는 사용자의 것이다.
    expect(references.takeAgentSelection("graph", at("f".repeat(40)))).toBe(false);
    expect(references.takePendingReference("commit")).toEqual({ kind: "commit", sha: sha.slice(0, 7) });
    expect(references.takeAgentSelection("review", at(sha))).toBe(false);
    expect(references.takeAgentSelection("graph", at(sha))).toBe(true);
    expect(references.takeAgentSelection("graph", at(sha))).toBe(false);
  });

  it("uses the mark once even when the next location is another one, and never marks a person's open", () => {
    references.openAkraReference({ kind: "commit", sha }, "agent");
    references.takePendingReference("commit");
    expect(references.takeAgentSelection("graph", at("f".repeat(40)))).toBe(false);
    expect(references.takeAgentSelection("graph", at(sha))).toBe(false);
    references.openAkraReference({ kind: "commit", sha });
    references.takePendingReference("commit");
    expect(references.takeAgentSelection("graph", at(sha))).toBe(false);
  });
});

describe("버릴 글이 있어 답을 기다리는 위치", () => {
  let release: () => void;
  let answer: (discard: boolean) => void;
  const reply = async (discard: boolean) => { answer(discard); await Promise.resolve(); await Promise.resolve(); };
  beforeEach(() => {
    vi.useFakeTimers();
    vi.mocked(askConfirm).mockReset().mockImplementation(() => new Promise((resolve) => { answer = resolve; }));
    ui.useUiStore.setState({ panel: "work" });
    release = holdUnsavedEdits("버릴까요?");
  });
  afterEach(() => { release(); vi.useRealTimers(); });

  it("10초 넘게 생각하고 버려도 누른 위치를 연다", async () => {
    references.openAkraReference({ kind: "review", path: "src/a.ts" });
    vi.setSystemTime(Date.now() + 60_000);
    expect(references.takePendingReference("review")).toBeNull();
    await reply(true);
    expect(ui.useUiStore.getState().panel).toBe("review");
    expect(references.takePendingReference("review")).toEqual({ kind: "review", path: "src/a.ts" });
  });

  it("취소한 위치는 남지 않는다", async () => {
    references.openAkraReference({ kind: "review", path: "src/a.ts" });
    await reply(false);
    expect(ui.useUiStore.getState().panel).toBe("work");
    release();
    ui.openPanel("review");
    expect(references.takePendingReference("review")).toBeNull();
  });

  it("그사이에 다른 패널을 부르면 앞의 위치를 버린다", async () => {
    references.openAkraReference({ kind: "commit", sha: "a".repeat(40) });
    ui.openPanel("graph");
    await reply(true);
    expect(ui.useUiStore.getState().panel).toBe("graph");
    expect(references.takePendingReference("commit")).toBeNull();
  });
});
