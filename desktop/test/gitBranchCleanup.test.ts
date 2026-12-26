// 합쳐진 로컬 브랜치를 찾고 지운다. 진짜 git 저장소와 가짜 gh 로 시험한다. 네트워크를 쓰지 않는다.
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { deleteMergedBranches, readMergedBranches } from "../src/main/gitBranchCleanup";
import type { GhRunner } from "../src/main/githubService";

describe("merged branches of this computer", () => {
  const base = mkdtempSync(join(tmpdir(), "akra-branch-cleanup-")), app = join(base, "app");
  afterAll(() => rmSync(base, { recursive: true, force: true, maxRetries: 5 }));
  const git = (...args: string[]) => execFileSync("git", ["-c", "user.name=T", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", ...args], { cwd: app, encoding: "utf8", windowsHide: true, stdio: ["ignore", "pipe", "pipe"] }).trim();
  const commit = (name: string) => { writeFileSync(join(app, name), name); git("add", name); git("commit", "-qm", name); return git("rev-parse", "HEAD"); };
  const branch = (name: string, ...commits: string[]) => { git("switch", "-q", "-c", name, "main"); return commits.map(commit); };
  const locals = () => git("for-each-ref", "--format=%(refname:lstrip=2)", "refs/heads").split(/\r?\n/).sort();

  const pulls: Record<string, { number: number; state: string; headRefOid: string; isCrossRepository: boolean }[]> = {};
  const pull = (name: string, number: number, headRefOid: string, state = "MERGED", isCrossRepository = false) => { pulls[name] = [{ number, state, headRefOid, isCrossRepository }]; };
  const gh: GhRunner = async (args, stdin) => {
    if (args[0] === "pr") return JSON.stringify([{ baseRefName: "main" }]);
    const { variables } = JSON.parse(stdin!) as { variables: Record<string, string> };
    return JSON.stringify({ data: { repository: Object.fromEntries(Object.entries(variables).filter(([key]) => /^b\d+$/.test(key)).flatMap(([key, name]) => [
      [`head${key.slice(1)}`, { nodes: pulls[name] ?? [] }], [`base${key.slice(1)}`, { totalCount: name === "next" ? 3 : 0 }]])) } });
  };

  beforeAll(() => {
    execFileSync("git", ["init", "-q", "-b", "main", app], { windowsHide: true });
    git("remote", "add", "origin", "https://github.com/sample/app.git");
    commit("first");
    pull("feat/squashed", 1, branch("feat/squashed", "one")[0]!);
    pull("feat/behind", 2, branch("feat/behind", "two", "three")[1]!);
    git("reset", "-q", "--hard", "HEAD~1");
    // PR 이 합쳐진 뒤에 이 PC 에서 커밋을 더했다.
    pull("feat/more", 3, branch("feat/more", "four", "five")[0]!);
    pull("feat/open", 4, branch("feat/open", "six")[0]!, "OPEN");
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
    git("branch", "release", "main");
    git("branch", "kept-name", "main");
    git("update-ref", "refs/remotes/origin/main", "main");
    git("update-ref", "refs/remotes/origin/release", "main");
    pull("feat/used", 9, branch("feat/used", "twelve")[0]!);
  });

  it("offers only the branches whose commits are in a merged PR or in the base", async () => {
    const found = await readMergedBranches(app, gh);
    expect(found).toMatchObject({ ok: true, base: "main", different: 1 });
    expect(Object.fromEntries(found.ok ? found.branches.map(({ name, number }) => [name, number]) : []))
      .toEqual({ "feat/squashed": 1, "feat/behind": 2, "feat/rebased": 7, "kept-name": null });
  });

  it("deletes only what was offered and has not moved since", async () => {
    git("branch", "-f", "feat/behind", "feat/more");
    expect(await deleteMergedBranches(app, ["feat/squashed", "feat/behind", "feat/rebased", "feat/mine"])).toEqual({ ok: true, deleted: 2, kept: 2 });
    expect(locals()).toEqual(["akra-agent/slot-1", "feat/behind", "feat/fork", "feat/mine", "feat/more", "feat/open", "feat/used", "kept-name", "main", "next", "release"]);
    expect(await deleteMergedBranches(base, ["feat/mine"])).toMatchObject({ ok: false });
  });
});
