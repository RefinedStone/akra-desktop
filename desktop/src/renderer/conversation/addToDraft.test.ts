import { afterAll, describe, expect, it, vi } from "vitest";

import type { FileAttachment } from "./fileAttachment";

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
      useUiStore.setState({ panel, reviewLayout: before, panelMaximized: true });
      focusComposer();
      expect(useUiStore.getState()).toMatchObject({ reviewLayout: after, panelMaximized: false });
    }
    expect(focus).toHaveBeenCalledTimes(3);
    focusComposer(() => false);
    expect(focus).toHaveBeenCalledTimes(3);
  });

  it("moves a draft with its images, and keeps the saved text when the new place cannot be saved", async () => {
    const saved = new Map<string, string>();
    let full = false;
    const localStorage = {
      get length() { return saved.size; }, key: (index: number) => [...saved.keys()][index] ?? null, getItem: (key: string) => saved.get(key) ?? null,
      setItem: (key: string, value: string) => { if (full) throw new Error("full"); saved.set(key, value); }, removeItem: (key: string) => void saved.delete(key),
    };
    vi.stubGlobal("window", { localStorage });
    const { setDraft, setFileList, useUiStore } = await import("../session/uiStore");
    const { imagesRead, useImageDrafts } = await import("./imageAttachments");
    const { moveDraft } = await import("./addToDraft");
    const image = { id: "1", name: "a.png", url: "data:image/png;base64,AA==" };
    for (const [to, isFull, left] of [["a", false, ""], ["b", true, "words"]] as const) {
      full = false;
      setDraft("home", "words");
      useImageDrafts.setState({ images: { home: [image] }, reading: {} });
      full = isFull;
      moveDraft("home", to);
      expect([useUiStore.getState().drafts[to], useUiStore.getState().drafts.home]).toEqual(["words", left]);
      expect(useImageDrafts.getState().images).toMatchObject({ [to]: [image], home: [] });
    }
    // 줄에 단 의견은 글이 된다. 빼 둔 것은 남는다.
    full = false;
    const file = (attachmentId: string, included: boolean) => ({ attachmentId, included, filePath: "a.ts", startLine: 3, endLine: 3, side: "new", sourceKind: "index_worktree",
      before: "", selected: "x", after: "", diffExcerpt: "", feedback: "이름을 바꿔 주세요." }) as FileAttachment;
    setDraft("home", "");
    setFileList("home", [file("1", true), file("2", false)]);
    moveDraft("home", "c");
    expect(useUiStore.getState().drafts.c).toBe("a.ts 3번째 줄 (변경 후)\n```\nx\n```\n\n이름을 바꿔 주세요.");
    expect(useUiStore.getState().fileLists).toMatchObject({ home: [{ attachmentId: "2" }] });
    // 읽는 중인 이미지는 옮기기 전에 기다린다.
    useImageDrafts.setState({ reading: { home: 1 } });
    let read = false;
    const waiting = imagesRead("home").then(() => { read = true; });
    await Promise.resolve();
    expect(read).toBe(false);
    useImageDrafts.setState({ reading: { home: 0 } });
    await waiting;
    await imagesRead("home");
  });
});
