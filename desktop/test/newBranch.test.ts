// 하던 일을 새 브랜치로 옮긴다. 진짜 git 저장소와 이 PC 의 임시 원격을 쓴다.
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { readBranchSummary } from "../src/main/gitBranch";
import { moveToNewBranch } from "../src/main/gitPublish";

describe("moveToNewBranch", () => {
  let base: string, app: string;
  const run = (cwd: string, ...args: string[]) => execFileSync("git", ["-c", "user.name=T", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false", ...args],
    { cwd, encoding: "utf8", windowsHide: true, stdio: ["ignore", "pipe", "pipe"] }).trim();
  const git = (...args: string[]) => run(app, ...args);
  const write = (name: string, text: string) => writeFileSync(join(app, name), text);
  const commit = (name: string) => { write(name, name); git("add", name); git("commit", "-qm", name); };
  const target = (name: string, from: string | null = "dev") => ({ name, from, headOid: git("rev-parse", "HEAD") });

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
