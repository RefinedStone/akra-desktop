import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { askConfirm } from "../design/askConfirm";
import { stepNav } from "./navHistory";
import { holdUnsavedEdits } from "./unsavedEdits";

vi.mock("../design/askConfirm", () => ({ askConfirm: vi.fn() }));

let ui: typeof import("./uiStore");
let initial: import("./uiStore").UiState;

beforeAll(async () => {
  vi.stubGlobal("navigator", { userAgent: "desktop-navigation-test" });
  vi.stubGlobal("window", {
    localStorage: { getItem: () => null },
    matchMedia: () => ({ matches: false }),
  });
  ui = await import("./uiStore");
  initial = ui.useUiStore.getState();
});

afterEach(() => {
  ui.useUiStore.setState(initial, true);
});

afterAll(() => {
  vi.unstubAllGlobals();
});

describe("theme", () => {
  const stored = new Map<string, string>();
  const system = { matches: false, listener: () => {} };
  let onStorage: (event: { key: string }) => void, stop: () => void, writable = true;
  const turnSystem = (dark: boolean) => { system.matches = dark; system.listener(); };
  const now = () => { const { theme, themeChoice, themeRevision } = ui.useUiStore.getState(); return { theme, themeChoice, themeRevision }; };
  beforeEach(() => {
    stored.clear();
    writable = true;
    Object.assign(window, {
      localStorage: { getItem: (key: string) => stored.get(key) ?? null, removeItem: (key: string) => stored.delete(key),
        setItem: (key: string, value: string) => { if (!writable) throw new Error("full"); stored.set(key, value); } },
      matchMedia: () => ({ matches: system.matches, addEventListener: (_: string, run: () => void) => { system.listener = run; }, removeEventListener: () => { system.listener = () => {}; } }),
      addEventListener: (_: string, run: typeof onStorage) => { onStorage = run; }, removeEventListener: () => {},
    });
    system.matches = false;
    stop = ui.followOtherWindows();
  });
  afterEach(() => { stop(); Object.assign(window, { localStorage: { getItem: () => null }, matchMedia: () => ({ matches: false }) }); });

  it("follows the system until the person picks, and again after the person goes back", () => {
    turnSystem(true);
    expect(now()).toMatchObject({ theme: "dark", themeChoice: "system" });
    ui.setTheme("light");
    turnSystem(false);
    turnSystem(true);
    expect(now()).toMatchObject({ theme: "light", themeChoice: "light" });
    ui.setTheme("system");
    expect(now()).toMatchObject({ theme: "dark", themeChoice: "system" });
    expect(stored.size).toBe(0);
  });

  it("counts a new choice of the same colour, so that an older prepared change is refused", () => {
    ui.setTheme("light");
    const before = now().themeRevision;
    ui.setTheme("light");
    expect(now().themeRevision).toBe(before);
    ui.setTheme("system");
    expect(now()).toEqual({ theme: "light", themeChoice: "system", themeRevision: before + 1 });
  });

  it("keeps a choice that could not be saved, and takes the choice of another window", () => {
    writable = false;
    ui.setTheme("light");
    onStorage({ key: "akra.other" });
    turnSystem(true);
    expect(now()).toMatchObject({ theme: "light", themeChoice: "light" });
    stored.set("akra.theme", "dark");
    onStorage({ key: "akra.theme" });
    expect(now()).toMatchObject({ theme: "dark", themeChoice: "dark" });
  });
});

describe("notices", () => {
  const focus = { hasFocus: () => true };
  const shown = () => ui.useUiStore.getState().toasts.map(({ text }) => text);
  beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal("document", focus);
    Object.assign(window, { setInterval: (run: () => void, ms: number) => setInterval(run, ms), clearInterval: (id: never) => clearInterval(id) });
  });
  afterEach(() => {
    vi.runOnlyPendingTimers();
    vi.useRealTimers();
    focus.hasFocus = () => true;
  });

  it("stay long enough to read and count only while the window is watched", () => {
    const failure = "push 실패: ".padEnd(100, "가");
    ui.toast("복사했습니다");
    focus.hasFocus = () => false;
    vi.advanceTimersByTime(600_000);
    expect(shown()).toEqual(["복사했습니다"]);
    focus.hasFocus = () => true;
    ui.toast(failure);
    vi.advanceTimersByTime(3_000);
    expect(shown()).toEqual([failure]);
    vi.advanceTimersByTime(7_000);
    expect(shown()).toEqual([failure]);
    vi.advanceTimersByTime(1_000);
    expect(shown()).toEqual([]);
  });

  it("can be closed, and keep only the last five", () => {
    for (let index = 0; index < 7; index += 1) ui.toast(`알림 ${index}`);
    expect(shown()).toEqual(["알림 2", "알림 3", "알림 4", "알림 5", "알림 6"]);
    ui.dismissToast(ui.useUiStore.getState().toasts[0]!.id);
    expect(shown()).toEqual(["알림 3", "알림 4", "알림 5", "알림 6"]);
    focus.hasFocus = () => false;
    vi.advanceTimersByTime(200);
    expect(vi.getTimerCount()).toBe(4);
  });
});

describe("navigation out of a maximized issues panel", () => {
  it.each(["thread-a", "thread-b"])("reveals the selected conversation %s while keeping the issues panel open", (threadId) => {
    ui.visit({ view: "thread", threadId: "thread-a" });
    ui.useUiStore.setState({ panel: "issues", panelMaximized: true });

    ui.visit({ view: "thread", threadId });

    const state = ui.useUiStore.getState();
    expect(state.view).toBe("thread");
    expect(state.panel).toBe("issues");
    expect(state.panelMaximized).toBe(false);
    expect(state.nav.entries[state.nav.index]).toEqual({ view: "thread", threadId });
    expect(state.nav.entries).toHaveLength(threadId === "thread-a" ? 2 : 3);
  });

  it("restores the conversation on both backward and forward navigation without adding a visit", () => {
    ui.visit({ view: "thread", threadId: "thread-a" });
    ui.visit({ view: "thread", threadId: "thread-b" });
    const entries = ui.useUiStore.getState().nav.entries;

    for (const [delta, threadId] of [[-1, "thread-a"], [1, "thread-b"]] as const) {
      ui.useUiStore.setState({ panel: "issues", panelMaximized: true });
      const nav = stepNav(ui.useUiStore.getState().nav, delta, () => true);
      expect(nav).not.toBeNull();

      expect(ui.showNavEntry(nav!)).toEqual({ view: "thread", threadId });

      const state = ui.useUiStore.getState();
      expect(state.view).toBe("thread");
      expect(state.panel).toBe("issues");
      expect(state.panelMaximized).toBe(false);
      expect(state.nav.entries).toBe(entries);
      expect(state.nav.entries[state.nav.index]).toEqual({ view: "thread", threadId });
    }
  });
});

describe("dot visibility while the issues panel is maximized", () => {
  it("keeps the dock open without treating the hidden conversation as visible", () => {
    ui.useUiStore.setState({ dotDock: { host: "cloud", dotId: "dot-1" }, panel: "issues", panelMaximized: true });

    expect(ui.isDotDockVisible(ui.useUiStore.getState(), "cloud", "dot-1")).toBe(false);
    expect(ui.useUiStore.getState().dotDock).toEqual({ host: "cloud", dotId: "dot-1" });

    ui.useUiStore.setState({ panelMaximized: false });
    expect(ui.isDotDockVisible(ui.useUiStore.getState(), "cloud", "dot-1")).toBe(true);
    expect(ui.isDotDockVisible(ui.useUiStore.getState(), "other-host", "dot-1")).toBe(false);
    expect(ui.isDotDockVisible(ui.useUiStore.getState(), "cloud", "dot-2")).toBe(false);
  });

  it.each([800, 1600])("reveals an explicitly opened dot in a %s-pixel window", (width) => {
    Object.defineProperty(window, "innerWidth", { configurable: true, value: width });
    ui.useUiStore.setState({ dotDock: { host: "cloud", dotId: "dot-1" }, panel: "issues", panelMaximized: true });
    ui.setDraft(ui.dotDraftKey("dot-1"), "keep this draft");

    ui.showDot("cloud", "dot-1");

    const state = ui.useUiStore.getState();
    expect(state.panel).toBe(width < 1400 ? null : "issues");
    expect(state.panelMaximized).toBe(false);
    expect(ui.isDotDockVisible(state, "cloud", "dot-1")).toBe(true);
    expect(state.drafts[ui.dotDraftKey("dot-1")]).toBe("keep this draft");
  });
});

describe("navigation epochs for asynchronous storage evidence", () => {
  it("invalidates an earlier thread request across home and back to the same thread", () => {
    ui.visit({ view: "thread", threadId: "thread-a" });
    const issuedAt = ui.useUiStore.getState().navigationRevision;
    ui.visit({ view: "home" });
    ui.visit({ view: "thread", threadId: "thread-a" });
    expect(ui.useUiStore.getState().navigationRevision).toBeGreaterThan(issuedAt);
    const beforeBack = ui.useUiStore.getState().navigationRevision;
    const back = stepNav(ui.useUiStore.getState().nav, -1, () => true)!;
    ui.showNavEntry(back);
    const forward = stepNav(ui.useUiStore.getState().nav, 1, () => true)!;
    ui.showNavEntry(forward);
    expect(ui.useUiStore.getState().navigationRevision).toBeGreaterThan(beforeBack);
    expect(ui.useUiStore.getState().view).toBe("thread");
  });
});

describe("drafts that survive a restart (#2839)", () => {
  const memory = () => {
    const values = new Map<string, string>();
    return { values, getItem: (key: string) => values.get(key) ?? null, setItem: (key: string, value: string) => void values.set(key, value),
      removeItem: (key: string) => void values.delete(key), key: (index: number) => [...values.keys()][index] ?? null,
      get length() { return values.size; } };
  };

  it("persists remote draft scopes without colliding with the local or another remote thread", async () => {
    const { remoteComposerKey, goalDraftKey } = await import("../conversation/composerAction");
    const storage = memory();
    const original = window.localStorage;
    Object.assign(window, { localStorage: storage });
    try {
      const a = remoteComposerKey("gateway", "a", "t1");
      const b = remoteComposerKey("gateway", "b", "t1");
      ui.setDraft("t1", "local");
      ui.setDraft(a, "remote A");
      ui.setDraft(b, "remote B");
      expect(ui.storedDrafts()).toEqual({ t1: "local", [a]: "remote A", [b]: "remote B" });
      ui.setDraft(a, "");
      expect(ui.storedDrafts()).toEqual({ t1: "local", [b]: "remote B" });
      ui.setDraft(goalDraftKey(a), "goal A");
      ui.setDraft(goalDraftKey(b), "goal B");
      const restored = ui.storedDrafts();
      expect(restored[b]).toBe("remote B");
      expect(restored[goalDraftKey(a)]).toBe("goal A");
      expect(restored[goalDraftKey(b)]).toBe("goal B");
      expect(restored[goalDraftKey(remoteComposerKey("other", "a", "t1"))]).toBeUndefined();
      expect(restored[goalDraftKey(remoteComposerKey("gateway", "a", "t2"))]).toBeUndefined();
    } finally {
      Object.assign(window, { localStorage: original });
    }
  });

  it("saves only the changed draft, keeps another window's drafts and drops sent ones", () => {
    const storage = memory();
    const original = window.localStorage;
    Object.assign(window, { localStorage: storage });
    try {
      // A dot window saved its own draft.
      storage.setItem("akra.drafts", JSON.stringify({ "dot:d1": "dot text", broken: 3 }));
      ui.setDraft("thread-1", "half written");
      expect(ui.storedDrafts()).toEqual({ "dot:d1": "dot text", "thread-1": "half written" });
      expect(storage.getItem("akra.drafts")).toBeNull();
      ui.setDraft("thread-1", "");
      expect(ui.storedDrafts()).toEqual({ "dot:d1": "dot text" });
      ui.handOffToNewThread("moved text");
      expect(ui.storedDrafts()[ui.HOME_DRAFT]).toBe("moved text");
      ui.setDraft(ui.HOME_DRAFT, "typed prompt");
      ui.handOffToNewThread("moved text");
      ui.handOffToNewThread("moved text");
      expect(ui.storedDrafts()[ui.HOME_DRAFT]).toBe("typed prompt\n\nmoved text");
    } finally {
      Object.assign(window, { localStorage: original });
    }
  });

  it("removes every draft of a deleted conversation, also what another window wrote", () => {
    const storage = memory();
    const original = window.localStorage;
    Object.assign(window, { localStorage: storage });
    try {
      ui.setDraft("deleted-1", "mine");
      ui.setDraft("kept-1", "stays");
      const theirs = (id: string, key: string) => storage.setItem(`akra.draft-record:${id}`, JSON.stringify({ schemaVersion: 1, key, text: "theirs", attachments: [], revision: Date.now() + 1_000 }));
      theirs("a", "deleted-1");
      theirs("b", JSON.stringify(["file-draft-v1", "host", "/work", "deleted-1"]));
      ui.forgetDrafts("deleted-1");
      expect(ui.storedDrafts()).toEqual({ "kept-1": "stays" });
      expect([...storage.values.values()].filter((value) => /mine|theirs/.test(value))).toEqual([]);
      expect(ui.useUiStore.getState().drafts["deleted-1"]).toBe("");
    } finally {
      Object.assign(window, { localStorage: original });
    }
  });

  it("keeps the newest 50 drafts and skips a huge one", () => {
    const storage = memory();
    const original = window.localStorage;
    Object.assign(window, { localStorage: storage });
    try {
      for (let index = 0; index < 55; index += 1) ui.setDraft(`thread-${index}`, `draft ${index}`);
      const kept = Object.keys(ui.storedDrafts());
      expect(kept).toHaveLength(50);
      expect(kept).not.toContain("thread-0");
      expect(kept).toContain("thread-54");
      ui.setDraft("thread-big", "x".repeat(20_001));
      expect(ui.storedDrafts()["thread-big"]).toBeUndefined();
      expect(ui.useUiStore.getState().drafts["thread-big"]).toHaveLength(20_001);
    } finally {
      Object.assign(window, { localStorage: original });
    }
  });

  it("does not revive a sent dot draft when its other window clears it during a thread save", () => {
    const storage = memory();
    storage.setItem("akra.drafts", JSON.stringify({ "dot:d1": "already sent", "thread-1": "old text" }));
    const original = window.localStorage;
    const read = storage.getItem;
    let interleaved = false;
    storage.getItem = (key) => {
      const snapshot = read(key);
      if (!interleaved && key === "akra.drafts") {
        interleaved = true;
        ui.setDraft("dot:d1", "");
      }
      return snapshot;
    };
    Object.assign(window, { localStorage: storage });
    try {
      ui.setDraft("thread-1", "latest thread text");
      expect(interleaved).toBe(true);
      expect(ui.storedDrafts()).toEqual({ "thread-1": "latest thread text" });
    } finally { Object.assign(window, { localStorage: original }); }
  });

  it("keeps another window's new draft when it writes just before this window commits", () => {
    const storage = memory();
    const original = window.localStorage;
    const write = storage.setItem;
    let interleaved = false;
    storage.setItem = (key, value) => {
      if (!interleaved) {
        interleaved = true;
        ui.setDraft("dot:d2", "other window text");
      }
      write(key, value);
    };
    Object.assign(window, { localStorage: storage });
    try {
      ui.setDraft("thread-2", "this window text");
      expect(interleaved).toBe(true);
      expect(ui.storedDrafts()).toEqual({ "dot:d2": "other window text", "thread-2": "this window text" });
    } finally { Object.assign(window, { localStorage: original }); }
  });

  it("commits immediately and lets the latest sequential edit or deletion of a thread win", () => {
    const storage = memory();
    const original = window.localStorage;
    Object.assign(window, { localStorage: storage });
    const now = vi.spyOn(Date, "now").mockReturnValue(123456789);
    try {
      ui.setDraft("same-thread", "first");
      ui.setDraft("same-thread", "second");
      expect(ui.storedDrafts()).toEqual({ "same-thread": "second" });
      ui.setDraft("same-thread", "");
      expect(ui.storedDrafts()).toEqual({});
    } finally { now.mockRestore(); Object.assign(window, { localStorage: original }); }
  });

  it("does not delete the draft that another window wrote after this window's last one", () => {
    const storage = memory();
    const original = window.localStorage;
    Object.assign(window, { localStorage: storage });
    try {
      ui.setDraft("delegation:/two-windows", "sent from this window");
      const [[, mine]] = [...storage.values] as [[string, string]];
      storage.setItem("akra.draft-record:other-window", JSON.stringify({ ...JSON.parse(mine), text: "typed in the other window", revision: JSON.parse(mine).revision + 1 }));
      ui.setDraft("delegation:/two-windows", "");
      expect(ui.useUiStore.getState().drafts["delegation:/two-windows"]).toBe("");
      expect(ui.storedDrafts()).toEqual({ "delegation:/two-windows": "typed in the other window" });
    } finally { Object.assign(window, { localStorage: original }); }
  });

  it("keeps the draft of another window when the handed text and comment go", () => {
    const storage = memory();
    const original = window.localStorage;
    Object.assign(window, { localStorage: storage });
    try {
      const comment = (id: string, included: boolean) => ({ attachmentId: id, included, filePath: "a.ts", startLine: 1, endLine: 1, before: "", selected: "x", after: "", diffExcerpt: "", feedback: "" }) as never;
      // 빼 둔 의견(2)은 넘기지 않았으므로 이 창에 남는다. 그때에도 다른 창의 글을 덮지 않는다.
      for (const kept of [[], [comment("2", false)]]) {
        storage.values.clear();
        ui.setDraft("handed", "copied here");
        ui.setFileList("handed", [comment("1", true), ...kept]);
        const mine = JSON.parse([...storage.values].at(-1)![1]);
        storage.setItem("akra.draft-record:other-window", JSON.stringify({ ...mine, text: "typed in the other window", attachments: [], revision: mine.revision + 1 }));
        ui.clearHandedDraft("handed");
        const { drafts, fileLists } = ui.useUiStore.getState();
        expect([drafts.handed, fileLists.handed]).toEqual(["", kept]);
        expect(ui.storedDrafts()).toEqual({ handed: "typed in the other window" });
      }
    } finally { Object.assign(window, { localStorage: original }); }
  });

  it("removes only what was sent and never writes this window's text over the other window's", async () => {
    const storage = memory();
    const original = window.localStorage;
    Object.assign(window, { localStorage: storage });
    try {
      const comment = (attachmentId: string, included: boolean) => ({ schemaVersion: 1, attachmentId, included, draftRevision: 1, createdAt: "", repositoryId: "", worktreeId: "", snapshotId: "",
        manifestId: "", fingerprint: "", origin: { hostId: "h", threadId: "t", worktree: "/w" }, side: "new", sourceKind: "index_worktree", filePath: "a.ts", startLine: 1, endLine: 1,
        before: "", selected: "x", after: "", diffExcerpt: "", feedback: "", partial: false, truncated: false, useOriginal: false, turnId: null, oldPath: null, headOid: null, staleReason: null }) as const;
      const [sent, added, excluded] = [comment("1", true), comment("2", true), comment("3", false)];
      ui.setFileList("sent", [sent, added, excluded]);
      ui.setDraft("sent", "typed after sending");
      ui.clearSentDraft("sent", "typed after sending", [sent]);
      expect(ui.useUiStore.getState().fileLists.sent).toEqual([added, excluded]);
      expect((await import("./draftStorage")).storedDraftRecords()).toMatchObject([{ key: "sent", text: "typed after sending", attachments: [added, excluded] }]);
      const mine = JSON.parse([...storage.values].at(-1)![1]);
      storage.setItem("akra.draft-record:other-window", JSON.stringify({ ...mine, text: "typed in the other window", attachments: [], revision: mine.revision + 1 }));
      ui.clearSentDraft("sent", "typed after sending", [added]);
      expect(ui.storedDrafts()).toEqual({ sent: "typed in the other window" });
    } finally { Object.assign(window, { localStorage: original }); }
  });

  it("keeps a form in the same store and reads an unreadable record as no form", () => {
    const storage = memory();
    const original = window.localStorage;
    Object.assign(window, { localStorage: storage });
    try {
      ui.setFormDraft("delegation:/work", { text: "instruction", mode: "new" });
      expect(ui.formDraft("delegation:/work")).toEqual({ text: "instruction", mode: "new" });
      expect(Object.keys(ui.storedDrafts())).toEqual(["delegation:/work"]);
      ui.setFormDraft("delegation:/work", null);
      expect(ui.formDraft("delegation:/work")).toBeNull();
      expect(ui.storedDrafts()).toEqual({});
      ui.setDraft("delegation:/work", "{broken");
      expect(ui.formDraft("delegation:/work")).toBeNull();
      ui.setDraft("delegation:/work", "");
    } finally { Object.assign(window, { localStorage: original }); }
  });

  it("keeps typing in memory when persistent storage rejects writes", () => {
    const storage = memory();
    storage.setItem = () => { throw new Error("QuotaExceededError"); };
    const original = window.localStorage;
    Object.assign(window, { localStorage: storage });
    try {
      expect(() => ui.setDraft("quota-thread", "keep typing")).not.toThrow();
      expect(ui.useUiStore.getState().drafts["quota-thread"]).toBe("keep typing");
    } finally { Object.assign(window, { localStorage: original }); }
  });


  it("does not delete another window's refreshed draft while trimming an older immutable record", () => {
    const storage = memory();
    const original = window.localStorage;
    Object.assign(window, { localStorage: storage });
    try {
      for (let index = 0; index < 50; index += 1) ui.setDraft(`thread-${index}`, `draft ${index}`);
      const oldest = [...storage.values.entries()].find(([, value]) => JSON.parse(value).key === "thread-0")!;
      expect(oldest).toBeDefined();
      const remove = storage.removeItem;
      let interleaved = false;
      storage.removeItem = (key) => {
        if (!interleaved && key === oldest[0]) {
          interleaved = true;
          ui.setDraft("thread-0", "refreshed by another window");
        }
        remove(key);
      };
      ui.setDraft("thread-50", "new draft");
      const saved = ui.storedDrafts();
      expect(interleaved).toBe(true);
      expect(Object.keys(saved)).toHaveLength(50);
      expect(saved["thread-0"]).toBe("refreshed by another window");
      expect(saved["thread-50"]).toBe("new draft");
      expect(saved["thread-1"]).toBeUndefined();
    } finally { Object.assign(window, { localStorage: original }); }
  });

});

describe("remote host writes (plan 37 A2)", () => {
  it("is off by default and separate from the Dots switch", () => {
    expect(ui.useUiStore.getState().remoteWriteHosts).toEqual([]);
    expect(ui.shownRemoteHosts(false, [], "cloud,chatgpt-poc")).toEqual([]);
    expect(ui.shownRemoteHosts(true, [], "cloud,chatgpt-poc")).toEqual(["cloud", "chatgpt-poc"]);
  });

  it("shows the Claude Code of this computer only after its own switch", () => {
    expect(ui.shownRemoteHosts(true, [], "cloud,claude")).toEqual(["cloud"]);
    expect(ui.shownRemoteHosts(true, ["claude"], "cloud,claude")).toEqual(["cloud", "claude"]);
    expect(ui.shownRemoteHosts(false, ["claude"], "cloud,claude")).toEqual(["claude"]);
    // 사이드바가 닫힌 동안 설정에서 켜고 꺼도 다시 권하지 않는다.
    expect(ui.useUiStore.getState().claudeOfferDone).toBe(false);
    const original = window.localStorage, stored = new Map<string, string>();
    Object.assign(window, { localStorage: { setItem: (key: string, value: string) => stored.set(key, value) } });
    ui.setRemoteHostWrites("claude", true);
    ui.setRemoteHostWrites("claude", false);
    Object.assign(window, { localStorage: original });
    expect(ui.useUiStore.getState().claudeOfferDone).toBe(true);
    expect(stored.get("akra.claudeOffer")).toBe("1");
  });

  it("shows only the allowed host while Dots is off and never allows the Dots cloud host", () => {
    ui.setRemoteHostWrites("chatgpt-poc", true);
    ui.setRemoteHostWrites(ui.DOTS_CLOUD_HOST, true);
    ui.setRemoteHostWrites("bad host", true);
    const writeHosts = ui.useUiStore.getState().remoteWriteHosts;
    expect(writeHosts).toEqual(["chatgpt-poc"]);
    expect(ui.shownRemoteHosts(false, writeHosts, "cloud,chatgpt-poc")).toEqual(["chatgpt-poc"]);
    ui.setRemoteHostWrites("chatgpt-poc", false);
    expect(ui.useUiStore.getState().remoteWriteHosts).toEqual([]);
  });
});

describe("account sidebar ownership", () => {
  it.each([
    [true, "cloud,chatgpt-poc", "cloud"],
    [true, "chatgpt-poc,cloud", "cloud"],
    [true, "cloud,cloud,chatgpt-poc", "cloud"],
    [true, "cloud", "cloud"],
    [true, "chatgpt-poc", null],
    [true, "", null],
    [false, "cloud,chatgpt-poc", null],
  ] as const)("selects one account owner: %s / %s", (enabled, hosts, expected) => {
    expect(ui.accountServiceHost(enabled, hosts)).toBe(expected);
  });

  it("keeps distinct execution hosts and their order, but not repeated registrations", () => {
    expect(ui.shownRemoteHosts(true, [], "chatgpt-poc,cloud,chatgpt-poc,other,cloud"))
      .toEqual(["chatgpt-poc", "cloud", "other"]);
    expect(ui.shownRemoteHosts(false, ["other", "chatgpt-poc"], "chatgpt-poc,cloud,other,chatgpt-poc"))
      .toEqual(["chatgpt-poc", "other"]);
  });
});

describe("버릴 글이 있는 패널", () => {
  let release: () => void;
  let answer: (discard: boolean) => void;
  const panel = () => ui.useUiStore.getState().panel;
  const reply = async (discard: boolean) => { answer(discard); await Promise.resolve(); await Promise.resolve(); };
  beforeEach(() => {
    vi.mocked(askConfirm).mockReset().mockImplementation(() => new Promise((resolve) => { answer = resolve; }));
    ui.useUiStore.setState({ panel: "work" });
    release = holdUnsavedEdits("버릴까요?");
  });
  afterEach(() => release());

  it("바꾸기 전에 한 번 묻고, 취소하면 그대로이고, 버리면 마지막에 부른 패널을 연다", async () => {
    ui.openPanel("review");
    expect(panel()).toBe("work");
    await reply(false);
    expect(panel()).toBe("work");
    ui.openPanel("review");
    ui.togglePanel("graph");
    expect(askConfirm).toHaveBeenCalledTimes(2);
    await reply(true);
    expect(panel()).toBe("graph");
  });

  it("닫기도 묻고, 함께 바뀌는 보기는 바로 바뀐다", async () => {
    ui.useUiStore.setState({ panel: null, view: "fleet" });
    expect(ui.useUiStore.getState()).toMatchObject({ panel: "work", view: "fleet" });
    await reply(true);
    expect(panel()).toBeNull();
  });

  it("대화를 옮기거나, 버릴 글이 없거나, 이미 버린다고 답했으면 묻지 않는다", () => {
    ui.visit({ view: "thread", threadId: "thread-a" });
    expect(panel()).toBe("work");
    ui.discardingUnsaved(() => ui.openPanel("review"));
    expect(panel()).toBe("review");
    release();
    release = holdUnsavedEdits();
    ui.openPanel("work");
    expect(panel()).toBe("work");
    expect(askConfirm).not.toHaveBeenCalled();
  });
});
