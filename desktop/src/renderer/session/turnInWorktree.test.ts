import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

describe("a turn in the same worktree", () => {
  // 화면 저장소는 시작할 때 창의 저장소를 읽는다.
  beforeAll(() => { vi.stubGlobal("window", { akra: { realFolders: async (folders: string[]) => folders }, localStorage: { getItem: () => null, setItem: () => undefined }, matchMedia: () => ({ matches: false }) }); });
  afterAll(() => vi.unstubAllGlobals());
  const running = async (threadId: string | null, terminals = {}) => {
    const { useDesktopStore } = await import("./desktopStore");
    const folder = (cwd: string) => ({ cwd, threads: [{ id: cwd }] });
    useDesktopStore.setState({ folders: ["/repo", "/repo/src", "/repo/docs", "/other"].map(folder) as never, activeThreadIds: threadId ? [threadId] : [], terminals });
  };

  it("counts the folders above and beside this one, up to the top of the repository", async () => {
    const { turnInWorktree } = await import("./turnInWorktree");
    for (const [active, expected] of [["/repo", true], ["/repo/src", true], ["/repo/docs", true], ["/other", false], [null, false]] as const) {
      await running(active);
      expect(await turnInWorktree("/repo/src", [{ path: "/repo" }])).toBe(expected);
    }
  });

  it("counts the turn of a Claude in a terminal, also when it waits for the person", async () => {
    const { turnInWorktree } = await import("./turnInWorktree");
    for (const [terminals, expected] of [[{ "/repo/docs": "running" }, true], [{ "/repo/docs": "approval" }, true], [{ "/repo/docs": "shell" }, false], [{ "/repo/docs": "open" }, false], [{ "/other": "running" }, false]] as const) {
      await running(null, terminals);
      expect(await turnInWorktree("/repo/src", [{ path: "/repo" }])).toBe(expected);
    }
  });

  it("knows a folder that was opened through a link", async () => {
    const { turnInWorktree } = await import("./turnInWorktree");
    const { useDesktopStore } = await import("./desktopStore");
    const realFolders = vi.fn(async (folders: string[]) => folders.map((folder) => folder.replace(/^\/link/, "/repo")));
    Object.assign(window, { akra: { realFolders } });
    const folders = ["/link/src", "/repo/docs", "/elsewhere"].map((cwd) => ({ cwd, threads: [{ id: cwd }] })) as never;
    for (const [active, expected] of [["/link/src", true], ["/repo/docs", true], ["/elsewhere", false]] as const) {
      useDesktopStore.setState({ folders, activeThreadIds: [active], terminals: {} });
      expect(await turnInWorktree("/link", [{ path: "/repo" }])).toBe(expected);
      expect(await turnInWorktree("/repo", [{ path: "/repo" }])).toBe(expected);
    }
    expect(realFolders).toHaveBeenCalledTimes(1);
  });

  it("holds the folder while it does not know where a running turn is", async () => {
    const { turnInWorktree } = await import("./turnInWorktree");
    const { useDesktopStore } = await import("./desktopStore");
    const show = (cwds: string[], active: string[]) => useDesktopStore.setState({ folders: cwds.map((cwd) => ({ cwd, threads: [{ id: cwd }] })) as never, activeThreadIds: active, terminals: {} });
    const realFolders = vi.fn(async (folders: string[]) => folders);
    Object.assign(window, { akra: { realFolders } });
    // 묻는 동안 다른 폴더의 턴이 시작되었다.
    show(["/held"], []);
    realFolders.mockImplementationOnce(async (folders) => { show(["/held", "/late"], ["/late"]); return folders; });
    expect(await turnInWorktree("/held", [{ path: "/held" }])).toBe(true);
    expect(await turnInWorktree("/held", [{ path: "/held" }])).toBe(false);
    // 묻지 못했다. 도는 턴이 없으면 막지 않는다. 다음에 다시 묻는다.
    show(["/unread"], ["/unread"]);
    realFolders.mockRejectedValueOnce(new Error("fixture"));
    expect(await turnInWorktree("/held", [{ path: "/held" }])).toBe(true);
    expect(await turnInWorktree("/held", [{ path: "/held" }])).toBe(false);
    show(["/nowhere"], []);
    realFolders.mockRejectedValueOnce(new Error("fixture"));
    expect(await turnInWorktree("/held", [{ path: "/held" }])).toBe(false);
  });

  it("knows the turn of the open thread that another app or a terminal runs", async () => {
    const { openThreadWorks } = await import("./turnInWorktree");
    const works = (status: string, durationMs: number | null, more = {}, items: object[] = []) => openThreadWorks({ openThreadId: "a", writerElsewhere: false, terminals: {},
      transcript: { turns: [{ id: "1", status, durationMs, items }] }, ...more } as never);
    expect(works("inProgress", null)).toBe(true);
    expect(works("interrupted", null, { writerElsewhere: true })).toBe(true);
    expect(works("interrupted", null)).toBe(false);
    expect(works("interrupted", 5, { writerElsewhere: true })).toBe(false);
    expect(works("completed", 5, { terminals: { a: "running" } })).toBe(true);
    expect(works("completed", 5, { terminals: { a: "open", b: "running" } })).toBe(false);
    // 답은 끝났고 백그라운드 명령만 남았다. 화면도 끝난 것으로 그린다.
    expect(works("completed", 5, { terminals: { a: "running" } }, [{ type: "agentMessage", phase: "final_answer" }])).toBe(false);
  });

  it("tells which turns of another app or a terminal ended", async () => {
    const { watchEndsElsewhere } = await import("./turnInWorktree");
    const now = (elsewhereThreadIds: string[], terminals: Record<string, string> | null = {}) => ({ elsewhereThreadIds, terminals }) as never;
    const endedElsewhere = (first: never, ...then: never[]) => { const ends = watchEndsElsewhere(first); return then.map(ends).at(-1); };
    expect(endedElsewhere(now(["a", "b"]), now(["b", "c"]))).toEqual(["a"]);
    expect(endedElsewhere(now([], { a: "running", b: "approval", c: "running", d: "open" }), now([], { a: "open", c: "approval", d: "open" }))).toEqual(["a", "b"]);
    // 백그라운드 명령만 오래 남은 것도 끝난 턴이다. 읽지 못한 것은 끝난 것이 아니다.
    expect(endedElsewhere(now([], { a: "running" }), now([], { a: "shell" }))).toEqual(["a"]);
    const runs = now([], { a: "running" }), unread = now([], null);
    expect(endedElsewhere(runs, unread)).toEqual([]);
    // 읽지 못하는 동안 끝난 턴은 다시 읽을 때 한 번 안다.
    for (const after of [{ a: "open" }, {}] as Record<string, string>[]) {
      expect(endedElsewhere(runs, unread, now([], after))).toEqual(["a"]);
      expect(endedElsewhere(runs, unread, now([], after), now([], { ...after }))).toEqual([]);
    }
    expect(endedElsewhere(runs, unread, now([], { a: "running" }))).toEqual([]);
    expect(endedElsewhere(unread, now([], { a: "open" }))).toEqual([]);
  });

  it("does not leave the branch when a turn started during the fetch", async () => {
    const { returnToBase } = await import("../conversation/returnToBase");
    await running(null);
    const gitReturnToBase = vi.fn(async () => ({ ok: true as const, updated: true }));
    const go = (gitFetch: () => Promise<{ ok: true }>) => returnToBase({ gitFetch, gitReturnToBase }, "/repo/src", "feat/a", "a", { name: "dev", root: "/repo" });
    await expect(go(async () => { await running("/repo/docs"); return { ok: true }; })).rejects.toThrow("턴이 시작되어");
    expect(gitReturnToBase).not.toHaveBeenCalled();
    await running(null);
    expect(await go(async () => ({ ok: true }))).toBe('폴더를 최신 dev 브랜치로 되돌렸습니다. 남은 feat/a 브랜치는 그래프의 "브랜치 정리"에서 지울 수 있습니다.');
  });
});
