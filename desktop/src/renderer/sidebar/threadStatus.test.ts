import { describe, expect, it } from "vitest";

import { useDesktopStore, type WorkspaceFolder, type WorkspaceThread } from "../session/desktopStore";
import { archiveBlocked, branchLabel, folderName, folderParents, nextChoice, placeName, projectSections, threadMark, usualBranch } from "./threadStatus";

const thread = { id: "t1", title: "작업" } as WorkspaceThread;

describe("archiveBlocked", () => {
  it("blocks a running turn that waits for approval although the mark shows approval", () => {
    const source = { activeThreadIds: ["t1"], unreadThreadIds: [], pendingApprovals: [{ threadId: "t1", kind: "command" }] } as never;
    expect(threadMark(thread, source)).toBe("approval");
    expect(archiveBlocked("t1", source)).toBe(true);
  });

  it("allows an idle thread", () => {
    expect(archiveBlocked("t1", { activeThreadIds: ["t2"] })).toBe(false);
  });
});

describe("isolated spaces", () => {
  const space = (project: string, digit: string) => `C:\\Users\\u\\.akra\\projects\\${project}\\runtime\\conversation-workspaces\\${digit.repeat(64)}`;
  const from = (cwd: string, origin?: string) => ({ cwd, threads: [{ id: cwd, ...(origin && { origin }) }] }) as WorkspaceFolder;
  const grouped = (...folders: WorkspaceFolder[]) => projectSections(folders).map(({ cwd, members }) => [cwd, members.length]);
  const sections = (...cwds: string[]) => grouped(...cwds.map((cwd) => from(cwd, "git@host:my/app.git")));
  const app = `my-app-${"0a".repeat(16)}`;

  it("shows the repository, not the hash", () => {
    expect(folderName(space(app, "b"))).toBe("my-app");
    expect(folderName(`/home/u/.akra/projects/app-0123456789ab/runtime/conversation-workspaces/${"c".repeat(64)}`)).toBe("app");
    expect(folderName(space(`${app}-${"1b".repeat(16)}`, "b"))).toBe("my-app");
    expect(folderName(space("app-0123456789ab-ba9876543210", "b"))).toBe("app-0123456789ab");
    expect(folderName("/w/projects/app-0123456789ab")).toBe("app-0123456789ab");
    expect(branchLabel(`akra-conversation/${"b".repeat(64)}`)).toBe("격리 공간");
    expect(branchLabel("feat/akra-conversation")).toBe("feat/akra-conversation");
  });

  it("puts its threads under the folder of the repository", () => {
    expect(sections(space(app, "b"), "C:\\w\\My App", "C:\\w\\other", space(app, "c"))).toEqual([["C:\\w\\My App", 3], ["C:\\w\\other", 1]]);
    expect(sections("/w/프로젝트", space("repository-0123456789ab", "b"))).toEqual([["/w/프로젝트", 2]]);
  });

  it("does not trust the name alone: a repository with another or no remote is a group of its own", () => {
    expect(grouped(from("/b/my-app", "git@host:b/my-app.git"), from(space(app, "b"), "git@host:a/my-app.git"))).toEqual([["/b/my-app", 1], [space(app, "b"), 1]]);
    expect(grouped(from("/b/my-app"), from(space(app, "b")))).toEqual([["/b/my-app", 1], [space(app, "b"), 1]]);
  });

  it("puts a thread that this window just made under its source, before the list tells its remote", () => {
    useDesktopStore.setState({ folders: [from("/w/my-app", "o")] });
    useDesktopStore.getState().addThreadToFolder(space(app, "b"), { id: "new", title: "", updatedAt: 1, branch: null, failed: false }, "/w/my-app");
    expect(grouped(...useDesktopStore.getState().folders)).toEqual([["/w/my-app", 2]]);
  });

  it("starts a new thread only in a folder that is certain", () => {
    const starts = (...cwds: string[]) => projectSections(cwds.map((cwd) => from(cwd, "o"))).map(({ startCwd }) => startCwd);
    expect(starts("/w/my-app", space(app, "b"), space(app, "c"))).toEqual(["/w/my-app"]);
    expect(starts(space(app, "b"))).toEqual([null]);
    expect(starts("/other", space(app, "b"), space(app, "c"))).toEqual(["/other", null]);
  });

  it("keeps one group of its own when no folder or two folders have the name", () => {
    expect(sections(space(app, "b"), space(app, "c"))).toEqual([[space(app, "b"), 2]]);
    expect(sections("/a/my-app", "/b/my-app", space(app, "b"))).toEqual([["/a/my-app", 1], ["/b/my-app", 1], [space(app, "b"), 1]]);
  });
});

describe("folders with the same name", () => {
  it("get the nearest folder above that tells them apart", () => {
    const parents = folderParents(["C:\\work\\app", "C:/home/app", "C:\\work\\api", "C:\\a\\web\\client", "C:\\b\\web\\client", "C:\\c\\client", "/app"]);
    expect([...parents]).toEqual([["C:\\work\\app", "work"], ["C:/home/app", "home"], ["C:\\a\\web\\client", "a/web"], ["C:\\b\\web\\client", "b/web"], ["C:\\c\\client", "c"], ["/app", "/"]]);
    expect(placeName("C:\\work\\app", parents)).toBe("app (work)");
    expect(placeName("C:\\work\\api", parents)).toBe("api");
  });

  it("are not two spellings of one folder, and not an isolated space or a chat without a project", () => {
    expect(folderParents(["C:\\work\\app", "c:/work/app/", "/x/app"]).get("c:/work/app/")).toBe("work");
    expect(folderParents(["C:\\work\\app", "c:/work/app/"]).size).toBe(0);
    expect([...folderParents(["C:\\work\\App", "c:/work/app", "C:\\home\\App"]).values()]).toEqual(["work", "work", "home"]);
    expect(folderParents(["\\\\NAS\\share\\app", "\\\\nas\\share\\app"]).size).toBe(0);
    expect(folderParents(["/work/App", "/home/app"]).size).toBe(0);
    expect(folderParents(["C:\\w\\my-app", `C:\\Users\\u\\.akra\\projects\\my-app-${"0a".repeat(16)}\\runtime\\conversation-workspaces\\${"b".repeat(64)}`]).size).toBe(0);
    expect(folderParents(["C:\\Users\\u\\Documents\\Codex\\2026-12-01\\hello", "C:\\w\\hello"]).size).toBe(0);
  });
});

describe("chats without a project", () => {
  const sections = (...cwds: string[]) => projectSections(cwds.map((cwd) => ({ cwd, threads: [] }))).map(({ cwd, startCwd, members }) => [folderName(cwd), startCwd, members.length]);

  it("are one group, because the Codex app makes a folder for each of them", () => {
    const chats = "C:\\Users\\u\\Documents\\Codex";
    expect(sections(`${chats}\\2026-12-25\\fix-it`, "C:\\w\\app", `${chats}\\2026-12-24\\what-is`)).toEqual([["프로젝트 없음", null, 2], ["app", "C:\\w\\app", 1]]);
    expect(sections("/home/u/Documents/Codex/2026-12-25/a")).toEqual([["프로젝트 없음", null, 1]]);
  });

  it("stay apart from threads of the folder that holds them", () => {
    expect(sections("/w/Codex", "/w/Codex/2026-12-25/a", "/w/Codex/2026-12-24/b")).toEqual([["Codex", "/w/Codex", 1], ["프로젝트 없음", null, 2]]);
  });

  it("do not take the folder of a project", () => {
    for (const cwd of ["C:\\w\\Codex", "/w/Codex/app", "/w/notes/2026-12-25/a", "/w/Codex/2026-12-25/a/src"]) expect(sections(cwd)[0]![1]).toBe(cwd);
  });
});

describe("usualBranch", () => {
  const on = (...branches: (string | null)[]) => usualBranch(branches.map((branch) => ({ branch }) as WorkspaceThread));

  it("is the branch that most threads of the folder share", () => {
    expect(on("feat/a", "dev", null, "dev", "feat/b")).toBe("dev");
  });

  it("is nothing when no two threads share a branch", () => {
    expect(on("main", "feat/a", null, null)).toBeNull();
    expect(on()).toBeNull();
  });
});

describe("threadMark", () => {
  it("marks a thread where the model asked while no window showed it (plan 36 §5.7)", () => {
    const source = { activeThreadIds: ["t1"], unreadThreadIds: [], pendingApprovals: [], askThreadIds: ["t1"] } as never;
    expect(threadMark(thread, source)).toBe("question");
    const asked = (ids: string[]) => ({ activeThreadIds: ["t1"], unreadThreadIds: [], pendingApprovals: [], questionIds: { t1: ids } }) as never;
    expect(threadMark(thread, asked(["ask-1"]))).toBe("question");
    expect(threadMark(thread, asked([]))).toBe("running");
    expect(threadMark(thread, { activeThreadIds: [], unreadThreadIds: [], pendingApprovals: [] } as never)).toBe("idle");
  });
});

const ORDER = ["a", "b", "c", "d", "e"];
const click = (chosen: string[], id: string, keys: string, anchor: string | null) =>
  [...nextChoice(new Set(chosen), id, { mod: keys.includes("mod"), shift: keys.includes("shift") }, ORDER, anchor)].sort();

describe("nextChoice", () => {
  it("adds and removes one with the mod key", () => {
    expect(click(["a"], "c", "mod", "a")).toEqual(["a", "c"]);
    expect(click(["a", "c"], "a", "mod", "c")).toEqual(["c"]);
  });

  it("takes the rows between the first one and the clicked one, in both directions", () => {
    expect(click(["b"], "d", "shift", "b")).toEqual(["b", "c", "d"]);
    expect(click(["b", "c", "d"], "a", "shift", "b")).toEqual(["a", "b"]);
    expect(click(["e"], "b", "mod shift", "a")).toEqual(["a", "b", "e"]);
  });

  it("takes only the clicked one when the first one is not in the list", () => {
    expect(click([], "c", "shift", null)).toEqual(["c"]);
    expect(click([], "c", "shift", "gone")).toEqual(["c"]);
  });
});
