// 합쳐진 로컬 브랜치를 찾고 지운다. 진짜 git 저장소와 가짜 gh 로 시험한다. 네트워크를 쓰지 않는다.
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

import { deleteMergedBranches, readMergedBranches } from "../src/main/gitBranchCleanup";
import type { GhRunner } from "../src/main/githubService";
import type * as GitStatus from "../src/main/gitStatus";
import type { MergedBranch } from "../src/shared/bridge";

/** git 이 브랜치를 지우거나(branch) 되돌리기(update-ref) 바로 전에 다른 터미널이 한 번 한 일이다. */
const terminal = vi.hoisted(() => ({ before: {} as Record<string, (() => void) | undefined> }));
vi.mock("../src/main/gitStatus", async (original) => {
  const real = await original<typeof GitStatus>();
  return { ...real, runGit: (...args: Parameters<typeof real.runGit>) => {
    for (const command of ["branch", "update-ref"]) if (args[1].includes(command)) {
      const act = terminal.before[command];
      terminal.before[command] = undefined;
      act?.();
    }
    return real.runGit(...args);
  } };
});

describe("merged branches of this computer", () => {
  const base = mkdtempSync(join(tmpdir(), "akra-branch-cleanup-")), app = join(base, "app");
  afterAll(() => rmSync(base, { recursive: true, force: true, maxRetries: 5 }));
  const git = (...args: string[]) => execFileSync("git", ["-c", "user.name=T", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", ...args], { cwd: app, encoding: "utf8", windowsHide: true, stdio: ["ignore", "pipe", "pipe"] }).trim();
  const commit = (name: string, text = name) => { writeFileSync(join(app, name), text); git("add", name); git("commit", "-qm", name); return git("rev-parse", "HEAD"); };
  const branch = (name: string, ...commits: string[]) => { git("switch", "-q", "-c", name, "main"); return commits.map((each) => commit(each)); };
  const oid = (name: string) => git("rev-parse", `refs/heads/${name}`);
  const read = async () => { const found = await readMergedBranches(app, gh); if (!found.ok) throw new Error(found.message); return found; };
  const listed = (branches: MergedBranch[], ...names: string[]) => branches.filter(({ name }) => names.includes(name));
  const locals = () => git("for-each-ref", "--format=%(refname:lstrip=2)", "refs/heads").split(/\r?\n/).sort();

  const pulls: Record<string, { number: number; state: string; headRefOid: string; isCrossRepository: boolean }[]> = {};
  const pull = (name: string, number: number, headRefOid: string, state = "MERGED", isCrossRepository = false) => { pulls[name] = [{ number, state, headRefOid, isCrossRepository }]; };
  const gh: GhRunner = async (args, stdin) => {
    if (args[0] === "pr") return JSON.stringify([{ baseRefName: "main" }]);
    const { variables } = JSON.parse(stdin!) as { variables: Record<string, string> };
    return JSON.stringify({ data: { repository: Object.fromEntries(Object.entries(variables).filter(([key]) => /^b\d+$/.test(key)).flatMap(([key, name]) => [
      // GitHub 은 요청한 수만큼만 준다. 여기에서는 최근에 합쳐진 10개이다.
      [`head${key.slice(1)}`, { nodes: (pulls[name] ?? []).filter(({ state }) => state === "MERGED").slice(0, 10) }],
      [`open${key.slice(1)}`, { totalCount: (pulls[name] ?? []).filter(({ state }) => state === "OPEN").length }], [`base${key.slice(1)}`, { totalCount: name === "next" ? 3 : 0 }]])) } });
  };

  beforeAll(() => {
    execFileSync("git", ["init", "-q", "-b", "main", app], { windowsHide: true });
    git("remote", "add", "origin", "https://github.com/sample/app.git");
    commit("first");
    // 기준에 있다가 되돌린 변경이다. 그 뒤에 갈라진 브랜치가 다시 넣었으면 아직 합쳐지지 않았다.
    commit("undone");
    git("revert", "--no-edit", "HEAD");
    branch("feat/redone", "undone");
    git("switch", "-q", "main");
    pull("feat/squashed", 1, branch("feat/squashed", "one")[0]!);
    pull("feat/behind", 2, branch("feat/behind", "two", "three")[1]!);
    git("reset", "-q", "--hard", "HEAD~1");
    // PR 이 합쳐진 뒤에 이 PC 에서 커밋을 더했다.
    pull("feat/more", 3, branch("feat/more", "four", "five")[0]!);
    pull("feat/open", 4, branch("feat/open", "six")[0]!, "OPEN");
    pull("feat/again", 10, branch("feat/again", "fourteen")[0]!);
    // 이름을 여러 번 쓴 브랜치이다. 합쳐진 PR 이 많고, 가장 오래된 PR 이 아직 열려 있다.
    const reused = branch("feat/reused", "thirteen")[0]!;
    pulls["feat/reused"] = Array.from({ length: 12 }, (_, index) => ({ number: 40 - index, state: index === 11 ? "OPEN" : "MERGED", headRefOid: reused, isCrossRepository: false }));
    pull("feat/fork", 5, branch("feat/fork", "seven")[0]!, "MERGED", true);
    pull("next", 6, branch("next", "eight")[0]!);
    pull("feat/rebased", 7, "0".repeat(40));
    branch("feat/rebased", "nine");
    branch("feat/mine", "ten");
    pull("akra-agent/slot-1", 8, branch("akra-agent/slot-1", "eleven")[0]!);
    git("switch", "-q", "main");
    // rebase 로 합쳐서 같은 변경의 번호만 다르다.
    commit("other");
    git("cherry-pick", "feat/rebased");
    // 같은 파일을 크게 바꾸었다가 되돌린 커밋이다. 둘의 변경을 더하면 한 번에 읽는 한도를 넘는다.
    commit("nine", "a long line of a generated file\n".repeat(300_000));
    commit("nine");
    // 기준에는 들여쓰기가 다른 것이 들어갔다. git 의 비교는 공백이 다른 변경도 같다고 한다.
    commit("indent.py", "if a:\n    b()\n    c()\n");
    git("switch", "-q", "-c", "feat/indent", "main~1");
    commit("indent.py", "if a:\n    b()\nc()\n");
    git("switch", "-q", "main");
    git("branch", "release", "main");
    git("branch", "kept-name", "main");
    git("update-ref", "refs/remotes/origin/main", "main");
    git("update-ref", "refs/remotes/origin/release", "main");
    pull("feat/used", 9, branch("feat/used", "twelve")[0]!);
  });

  it("offers only the branches whose commits are in a merged PR or in the base", async () => {
    const found = await read();
    expect(found).toMatchObject({ base: "main", different: 1 });
    expect(Object.fromEntries(found.branches.map(({ name, number }) => [name, number])))
      .toEqual({ "feat/squashed": 1, "feat/behind": 2, "feat/again": 10, "feat/rebased": 7, "kept-name": null });
  });

  it("leaves a branch that a rebase or a bisect writes when it ends", async () => {
    mkdirSync(join(app, ".git", "rebase-merge"));
    writeFileSync(join(app, ".git", "rebase-merge", "head-name"), "refs/heads/feat/squashed\n");
    writeFileSync(join(app, ".git", "BISECT_START"), "feat/behind\n");
    const { branches } = await read();
    rmSync(join(app, ".git", "rebase-merge"), { recursive: true });
    rmSync(join(app, ".git", "BISECT_START"));
    expect(branches.map(({ name }) => name).sort()).toEqual(["feat/again", "feat/rebased", "kept-name"]);
  });

  it("keeps a branch that moved, was checked out, or began a rebase just before git deletes it", async () => {
    const { branches } = await read(), all = listed(branches, "feat/again", "feat/squashed", "feat/behind", "feat/rebased", "kept-name");
    git("config", "branch.feat/rebased.merge", "refs/heads/feat/rebased");
    // 한 브랜치는 새 커밋으로 옮기고, 한 브랜치는 다른 작업 트리가 꺼내고, 한 브랜치는 그 작업 트리에서 rebase 하다가 충돌로 멈춘다.
    terminal.before.branch = () => {
      git("branch", "-f", "feat/behind", "feat/more");
      git("worktree", "add", "-q", join(base, "tree"), "feat/squashed");
      git("worktree", "add", "-q", join(base, "rebasing"), "kept-name");
      expect(() => git("-C", join(base, "rebasing"), "rebase", "-q", "--onto", "feat/indent", "main~2", "kept-name")).toThrow();
      expect(git("-C", join(base, "rebasing"), "branch", "--show-current")).toBe("");
    };
    expect(await deleteMergedBranches(app, all)).toEqual({ ok: true, deleted: 2, kept: 3 });
    expect(oid("kept-name")).toBe(all.find(({ name }) => name === "kept-name")!.oid);
    git("-C", join(base, "rebasing"), "rebase", "--abort");
    git("worktree", "remove", "--force", join(base, "rebasing"));
    expect(oid("feat/behind")).toBe(oid("feat/more"));
    expect(oid("feat/squashed")).toBe(all.find(({ name }) => name === "feat/squashed")!.oid);
    expect(locals()).not.toContain("feat/rebased");
    expect(() => git("config", "branch.feat/rebased.merge")).toThrow();
  });

  it("restores the other branches when one cannot be restored, and says how to do it by hand", async () => {
    git("branch", "feat/lock-1", "main~1");
    git("branch", "feat/lock-2", "main~1");
    const { branches } = await read(), all = listed(branches, "feat/lock-1", "feat/lock-2"), first = all[0]!, lock = join(app, ".git", "refs", "heads", ...`${first.name}.lock`.split("/"));
    const moved = oid("feat/mine");
    terminal.before.branch = () => { for (const { name } of all) git("branch", "-f", name, moved); };
    terminal.before["update-ref"] = () => writeFileSync(lock, "");
    const result = await deleteMergedBranches(app, all);
    rmSync(lock);
    expect(result).toMatchObject({ ok: false, message: expect.stringMatching(new RegExp(`되돌리세요:\ngit branch ${first.name} ${moved}$`)) });
    expect(oid(all[1]!.name)).toBe(moved);
  });

  it("deletes only the commits that a window has shown", async () => {
    const [kept] = listed((await read()).branches, "kept-name");
    // 다른 창이 그 사이에 목록을 다시 읽어도 이 창이 본 커밋만 지운다.
    git("branch", "-f", "kept-name", "main~1");
    await read();
    expect(await deleteMergedBranches(app, [kept, { ...kept!, oid: oid("feat/mine"), name: "feat/mine" }, null])).toEqual({ ok: true, deleted: 0, kept: 3 });
    expect(locals()).toEqual(expect.arrayContaining(["kept-name", "feat/mine", "main", "next", "release", "feat/open", "feat/fork", "feat/indent", "akra-agent/slot-1"]));
    expect(await deleteMergedBranches(base, [kept])).toMatchObject({ ok: false });
  });
});
