// 하던 일을 새 브랜치로 옮기고, 병합된 브랜치를 떠난다. 진짜 git 저장소와 이 PC 의 임시 원격을 쓴다.
import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { readBranchSummary } from "../src/main/gitBranch";
import { fastForward, moveToNewBranch, returnToBase } from "../src/main/gitPublish";
import type * as GitStatus from "../src/main/gitStatus";

/** 검사한 뒤 이 git 명령이 시작하기 전에 터미널이 한 일이다. */
const terminal = vi.hoisted(() => ({ before: {} as Record<string, () => void> }));
vi.mock("../src/main/gitStatus", async (original) => {
  const real = await original<typeof GitStatus>();
  return { ...real, runGit: (...args: Parameters<typeof real.runGit>) => { terminal.before[args[1][0]!]?.(); return real.runGit(...args); } };
});

describe("leaving a branch", () => {
  let base: string, app: string;
  const run = (cwd: string, ...args: string[]) => execFileSync("git", ["-c", "user.name=T", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false", ...args],
    { cwd, encoding: "utf8", windowsHide: true, stdio: ["ignore", "pipe", "pipe"] }).trim();
  const git = (...args: string[]) => run(app, ...args);
  const write = (name: string, text: string) => writeFileSync(join(app, name), text);
  const commit = (name: string) => { write(name, name); git("add", name); git("commit", "-qm", name); };
  const target = (name: string, from: string | null = "dev") => ({ name, from, headOid: git("rev-parse", "HEAD"), restore: true });
  const hook = (text: string) => {
    const path = join(app, ".git", "hooks", "post-checkout");
    mkdirSync(join(app, ".git", "hooks"), { recursive: true });
    writeFileSync(path, `#!/bin/sh\n${text}\n`);
    chmodSync(path, 0o755);
    git("config", "core.hooksPath", ".git/hooks");
  };

  beforeEach(() => {
    base = mkdtempSync(join(tmpdir(), "akra-new-branch-"));
    app = join(base, "app");
    mkdirSync(app);
    run(base, "init", "-q", "--bare", "-b", "dev", "origin.git");
    git("init", "-q", "-b", "dev");
    git("remote", "add", "origin", join(base, "origin.git"));
    commit("first");
    git("push", "-q", "-u", "origin", "dev");
    git("remote", "set-head", "origin", "dev");
  });
  afterEach(() => { terminal.before = {}; });
  afterEach(() => rmSync(base, { recursive: true, force: true, maxRetries: 5 }));

  it("moves the changes and the unpushed commits, and puts the old branch back at its remote", async () => {
    git("config", "branch.autoSetupMerge", "always");
    commit("mine");
    write("first", "changed");
    write("staged", "staged");
    git("add", "staged");
    const head = git("rev-parse", "HEAD");
    expect(await moveToNewBranch(app, target("feat/로그인"))).toEqual({ ok: true, restored: true });
    expect(git("symbolic-ref", "--short", "HEAD")).toBe("feat/로그인");
    expect(git("rev-parse", "HEAD")).toBe(head);
    expect(git("rev-parse", "dev")).toBe(git("rev-parse", "origin/dev"));
    expect(git("status", "--porcelain").split("\n").sort()).toEqual(["A  staged", "M first"].sort());
    expect(() => git("config", "branch.feat/로그인.merge")).toThrow();
  });

  it("leaves the old branch where it is when nothing is unpushed or the remote has other commits", async () => {
    expect(await moveToNewBranch(app, target("feat/a"))).toEqual({ ok: true, restored: false });
    git("switch", "-q", "dev");
    git("commit", "-q", "--allow-empty", "-m", "theirs");
    git("push", "-q");
    git("reset", "-q", "--hard", "HEAD~1");
    commit("mine");
    const mine = git("rev-parse", "HEAD");
    expect(await moveToNewBranch(app, target("feat/b"))).toEqual({ ok: true, restored: false });
    expect(git("rev-parse", "dev")).toBe(mine);
  });

  it("does not put the old branch back when the screen did not say so", async () => {
    commit("mine");
    const mine = git("rev-parse", "HEAD");
    expect(await moveToNewBranch(app, { ...target("feat/a"), restore: false })).toEqual({ ok: true, restored: false });
    expect(git("rev-parse", "dev")).toBe(mine);
  });

  it("keeps the commits that were shown when a terminal switches the branch at the same moment", async () => {
    git("branch", "other");
    commit("mine");
    const mine = git("rev-parse", "HEAD");
    terminal.before.switch = () => git("switch", "-q", "other");
    expect(await moveToNewBranch(app, target("feat/a"))).toEqual({ ok: true, restored: true });
    expect([git("symbolic-ref", "--short", "HEAD"), git("rev-parse", "feat/a")]).toEqual(["feat/a", mine]);
  });

  it("looks at the repository after a hook, not at the exit code", async () => {
    commit("mine");
    const mine = git("rev-parse", "HEAD");
    hook("echo hook says no >&2; exit 1");
    expect(await moveToNewBranch(app, target("feat/a"))).toEqual({ ok: true, restored: true, warning: "hook says no" });
    expect([git("symbolic-ref", "--short", "HEAD"), git("rev-parse", "dev")]).toEqual(["feat/a", git("rev-parse", "origin/dev")]);
    // hook 이 다른 브랜치로 갔다. 떠난 브랜치는 건드리지 않는다.
    git("branch", "-f", "dev", mine);
    git("branch", "other", "origin/dev");
    git("config", "core.hooksPath", "none");
    git("switch", "-q", "dev");
    hook("git symbolic-ref HEAD refs/heads/other");
    expect(await moveToNewBranch(app, target("feat/b"))).toMatchObject({ ok: false });
    expect(git("rev-parse", "dev")).toBe(mine);
  });

  it("starts a branch from a commit without a branch", async () => {
    git("switch", "-q", "--detach");
    expect(await moveToNewBranch(app, target("feat/a", null))).toEqual({ ok: true, restored: false });
    expect(git("symbolic-ref", "--short", "HEAD")).toBe("feat/a");
  });

  it("refuses a bad name, a name in use, and a repository that moved since it was shown", async () => {
    for (const name of ["", "-f", "a b", "a..b", "HEAD~1"]) expect(await moveToNewBranch(app, target(name))).toMatchObject({ ok: false });
    expect(await moveToNewBranch(app, target("dev"))).toEqual({ ok: false, message: "이 저장소에 dev 브랜치가 이미 있습니다." });
    git("push", "-q", "origin", "dev:feat/theirs");
    expect(await moveToNewBranch(app, target("feat/theirs"))).toEqual({ ok: false, message: "origin에 feat/theirs 브랜치가 이미 있습니다." });
    expect(await moveToNewBranch(app, target("feat/a", "main"))).toMatchObject({ ok: false });
    expect(await moveToNewBranch(app, { ...target("feat/a"), headOid: "0".repeat(40) })).toMatchObject({ ok: false });
    expect(git("branch", "--format=%(refname:short)")).toBe("dev");
  });

  /** PR 이 GitHub 에서 병합됐다. `origin` 의 dev 에는 이 PC 에 없는 커밋이 있다. */
  const merged = () => {
    git("switch", "-q", "-c", "feat/a");
    commit("mine");
    run(base, "clone", "-q", "origin.git", "github");
    run(join(base, "github"), "commit", "-q", "--allow-empty", "-m", "squashed");
    run(join(base, "github"), "push", "-q");
    git("fetch", "-q");
    return { from: "feat/a", headOid: git("rev-parse", "HEAD"), base: "dev" };
  };
  const place = () => [git("symbolic-ref", "--short", "HEAD"), git("log", "-1", "--format=%s")];

  it("goes to the newest base and leaves the merged branch and the new files", async () => {
    const target = merged();
    write("notes", "untracked");
    expect(await returnToBase(app, target)).toEqual({ ok: true, updated: true });
    expect(place()).toEqual(["dev", "squashed"]);
    expect([git("rev-parse", "feat/a"), git("status", "--porcelain"), git("config", "branch.dev.merge")]).toEqual([target.headOid, "?? notes", "refs/heads/dev"]);
    // 이 PC 에 dev 가 없으면 만든다.
    git("switch", "-q", "feat/a");
    git("branch", "-qD", "dev");
    expect(await returnToBase(app, target)).toEqual({ ok: true, updated: true });
    expect([...place(), git("rev-parse", "--abbrev-ref", "dev@{upstream}")]).toEqual(["dev", "squashed", "origin/dev"]);
  });

  it("does not write over an ignored file of this computer", async () => {
    const target = merged(), github = join(base, "github");
    writeFileSync(join(github, "local.env"), "theirs");
    run(github, "add", "local.env");
    run(github, "commit", "-qm", "env");
    run(github, "push", "-q");
    git("fetch", "-q");
    writeFileSync(join(app, ".git", "info", "exclude"), "local.env\n");
    write("local.env", "mine");
    const kept = async (result: Promise<{ ok: boolean }>) => {
      expect(await result).toMatchObject({ ok: false, message: expect.stringContaining("local.env") });
      expect(readFileSync(join(app, "local.env"), "utf8")).toBe("mine");
    };
    await kept(returnToBase(app, target));
    git("switch", "-q", "-c", "other", "origin/dev~1");
    await kept(fastForward(app, { branch: "other", headOid: git("rev-parse", "HEAD"), tip: git("rev-parse", "origin/dev") }));
  });

  it("goes to a base that does not have the folder of the conversation", async () => {
    const target = merged();
    mkdirSync(join(app, "src"));
    commit("src/only-here");
    expect(await returnToBase(join(app, "src"), { ...target, headOid: git("rev-parse", "HEAD") })).toEqual({ ok: true, updated: true });
    expect([...place(), existsSync(join(app, "src"))]).toEqual(["dev", "squashed", false]);
  });

  it("keeps the commits that only this computer has on the base", async () => {
    commit("local");
    git("switch", "-q", "-c", "other", "HEAD~1");
    const target = merged();
    expect(await returnToBase(app, target)).toEqual({ ok: true, updated: false });
    expect(place()).toEqual(["dev", "local"]);
  });

  it("stays on the merged branch when it would disturb other work", async () => {
    const target = merged();
    const refused = async (change: Partial<typeof target>, message: string) => {
      const result = await returnToBase(app, { ...target, ...change });
      expect(result.ok ? "" : result.message).toContain(message);
      expect(git("symbolic-ref", "--short", "HEAD")).toBe("feat/a");
    };
    await refused({ headOid: "0".repeat(40) }, "그 사이에 브랜치가 바뀌었습니다.");
    await refused({ base: "-f" }, "브랜치 이름이 올바르지 않습니다.");
    await refused({ base: "gone" }, "origin 에 gone 브랜치가 없습니다.");
    // 기준 브랜치를 앞으로 옮기기 바로 전에 다른 곳에서 커밋이 생겼다. 덮지 않는다.
    const theirs = git("commit-tree", "-p", "dev", "-m", "theirs", "dev^{tree}"), old = git("rev-parse", "dev");
    terminal.before.fetch = () => git("update-ref", "refs/heads/dev", theirs);
    await refused({}, "dev 브랜치가 그 사이에 바뀌어서");
    expect(git("rev-parse", "dev")).toBe(theirs);
    terminal.before = {};
    git("update-ref", "refs/heads/dev", old);
    write("first", "changed");
    await refused({}, "커밋하지 않은 변경이 있어서");
    git("checkout", "-q", "first");
    git("worktree", "add", "-q", join(base, "space"), "dev");
    await refused({}, "에서 쓰고 있습니다.");
  });

  it("offers the usual base only in the main folder, when no other folder uses it", async () => {
    git("remote", "set-url", "origin", "https://github.com/sample/returning.git");
    git("switch", "-q", "-c", "feat/a");
    commit("mine");
    const offered = async (cwd = app, headRefOid = git("rev-parse", "HEAD")) => {
      const read = await readBranchSummary(cwd, true, async (args) => JSON.stringify(args.includes("baseRefName") ? [{ baseRefName: "dev" }]
        : [{ number: 1, url: "https://github.com/sample/returning/pull/1", state: "MERGED", baseRefName: "feat/stacked", headRefOid }]));
      return read.ok && read.returnTo;
    };
    mkdirSync(join(app, "src"));
    const offer = await offered(join(app, "src"));
    expect(offer).toEqual({ name: "dev", root: git("rev-parse", "--show-toplevel") });
    expect(await offered(app, "0".repeat(40))).toBeUndefined();
    git("worktree", "add", "-q", "-b", "feat/b", join(base, "space"));
    expect(await offered(join(base, "space"))).toBeUndefined();
    expect(await offered()).toEqual(offer);
    run(join(base, "space"), "switch", "-q", "dev");
    expect(await offered()).toBeUndefined();
  });

  it("knows the branch that receives the PRs", async () => {
    const summary = async (state?: string, bases = ["dev"]) => {
      const read = await readBranchSummary(app, true, async (args) => args.includes("baseRefName")
        ? JSON.stringify(bases.map((baseRefName) => ({ baseRefName }))) : JSON.stringify(state ? [{ number: 1, url: "https://github.com/sample/landing/pull/1", state, baseRefName: "main" }] : []));
      return read.ok && read.landing;
    };
    // 처음 읽은 대상을 기억하므로 PR 이 없는 저장소는 이름이 다르다. 거기서는 바로 push 하는 것이 보통이다.
    git("remote", "set-url", "origin", "https://github.com/sample/no-pull-requests.git");
    expect(await summary(undefined, [])).toBeUndefined();
    git("remote", "set-url", "origin", "https://github.com/sample/landing.git");
    git("remote", "set-head", "origin", "--delete");
    expect(await summary()).toBe(true);
    expect(await summary("MERGED")).toBe(true);
    // `dev` 를 `main` 으로 올리는 PR 이 열려 있다. 고친 커밋은 `dev` 에 올린다.
    expect(await summary("OPEN")).toBeUndefined();
    git("switch", "-q", "-c", "feat/a");
    expect(await summary()).toBeUndefined();
  });
});
