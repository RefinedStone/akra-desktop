// 브랜치의 커밋과 PR 읽기이다 (R10). 실제 git 저장소와 가짜 gh 로 시험한다. 네트워크를 쓰지 않는다.
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

import { afterAll, beforeEach, describe, expect, it } from "vitest";

import { checksRollup, clearPullRequestCache, parseCommitLog, parseGitHubRemote, parsePullRequest, readBranchSummary, readCommitDiff, readGitHubRepository } from "../src/main/gitBranch";
import { type GhRunner, readReviewPrompt } from "../src/main/githubService";

describe("branch summary parsing", () => {
  it("reads owner/name from GitHub remote addresses only", () => {
    expect(parseGitHubRemote("https://github.com/sample/widgets.git")).toBe("sample/widgets");
    expect(parseGitHubRemote("https://github.com/sample/widgets")).toBe("sample/widgets");
    expect(parseGitHubRemote("git@github.com:sample/wid.gets.git\n")).toBe("sample/wid.gets");
    expect(parseGitHubRemote("ssh://git@github.com/sample/widgets.git")).toBe("sample/widgets");
    expect(parseGitHubRemote("https://gitlab.com/sample/widgets.git")).toBeNull();
    expect(parseGitHubRemote("https://github.com.evil.example/sample/widgets")).toBeNull();
    expect(parseGitHubRemote("")).toBeNull();
  });

  it("reads git log records", () => {
    const output = "aaa\0aa\x00100\0Kim\0fix: one\0bbb\0bb\x0090\0Lee\0feat: two \x1f with \x1e and \t tab\0";
    expect(parseCommitLog(output)).toEqual([
      { sha: "aaa", shortSha: "aa", committedAt: 100, author: "Kim", subject: "fix: one" },
      { sha: "bbb", shortSha: "bb", committedAt: 90, author: "Lee", subject: "feat: two \x1f with \x1e and \t tab" },
    ]);
    expect(parseCommitLog("")).toEqual([]);
  });

  it("skips a PR that a fork opened from a branch with the same name", () => {
    const pull = (number: number, isCrossRepository: boolean) => ({ number, url: `https://github.com/sample/widgets/pull/${number}`, state: "OPEN", baseRefName: "main", isCrossRepository });
    expect(parsePullRequest(JSON.stringify([pull(9, true), pull(4, false)]))?.number).toBe(4);
    expect(parsePullRequest(JSON.stringify([pull(9, true)]))).toBeNull();
    expect(parsePullRequest("[]")).toBeNull();
  });

  it("tells a repository without checks apart from checks that have not started", () => {
    const pull = (change: object) => parsePullRequest(JSON.stringify([{ number: 1, url: "https://github.com/a/b/pull/1", state: "OPEN", statusCheckRollup: [], mergeStateStatus: "CLEAN",
      updatedAt: new Date(Date.now() - 600_000).toISOString(), ...change }]))?.withoutChecks;
    expect(pull({})).toBe(true);
    expect(pull({ updatedAt: new Date().toISOString() }), "a check starts some seconds after the push").toBeUndefined();
    expect(pull({ mergeStateStatus: "BLOCKED" }), "a required check or review is missing").toBeUndefined();
    expect(pull({ statusCheckRollup: [{ state: "SUCCESS" }] })).toBeUndefined();
  });

  it("reduces the checks to one state", () => {
    expect(checksRollup([])).toBeNull();
    expect(checksRollup(null)).toBeNull();
    expect(checksRollup([{ status: "COMPLETED", conclusion: "SUCCESS" }, { status: "COMPLETED", conclusion: "SKIPPED" }])).toBe("SUCCESS");
    expect(checksRollup([{ status: "COMPLETED", conclusion: "SUCCESS" }, { status: "IN_PROGRESS", conclusion: "" }])).toBe("PENDING");
    expect(checksRollup([{ status: "IN_PROGRESS", conclusion: "" }, { status: "COMPLETED", conclusion: "FAILURE" }])).toBe("FAILURE");
    expect(checksRollup([{ state: "PENDING" }])).toBe("PENDING");
    expect(checksRollup([{ state: "SUCCESS" }])).toBe("SUCCESS");
    expect(checksRollup([{ state: "ERROR" }])).toBe("FAILURE");
  });
});

describe("branch summary in a real repository", () => {
  const base = mkdtempSync(join(tmpdir(), "akra-branch-"));
  afterAll(() => rmSync(base, { recursive: true, force: true, maxRetries: 5 }));
  const remote = join(base, "remote.git");
  const root = join(base, "work");
  const gitIn = (cwd: string, ...args: string[]) =>
    execFileSync("git", ["-c", "user.name=Tester", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", ...args], { cwd, encoding: "utf8" });
  const git = (...args: string[]) => gitIn(root, ...args);
  const commit = (path: string, message: string) => {
    writeFileSync(join(root, path), `${message}\n`);
    git("add", ".");
    git("commit", "-q", "-m", message);
  };
  const noPullRequest: GhRunner = async () => "[]";
  beforeEach(() => clearPullRequestCache());

  it("lists the commits after the default branch and marks the pushed ones", async () => {
    gitIn(base, "init", "-q", "--bare", "-b", "main", "remote.git");
    gitIn(base, "clone", "-q", remote, "work");
    git("checkout", "-q", "-b", "main");
    commit("a.txt", "init");
    git("push", "-q", "-u", "origin", "main");
    git("remote", "set-head", "origin", "main");
    git("checkout", "-q", "-b", "feat/x");
    commit("b.txt", "feat: pushed");
    git("push", "-q", "-u", "origin", "feat/x");
    commit("c.txt", "feat: local only");

    const summary = await readBranchSummary(root, false, noPullRequest);
    expect(summary).toMatchObject({ ok: true, branch: "feat/x", remoteBranch: "origin/feat/x", base: "origin/main", repository: null,
      pullRequest: null, truncated: false, hasUnpushedCommits: true });
    if (!summary.ok) return;
    expect(summary.commits.map((item) => [item.subject, item.pushed, item.author])).toEqual([
      ["feat: local only", false, "Tester"],
      ["feat: pushed", true, "Tester"],
    ]);

    const diff = await readCommitDiff(root, summary.commits[0]!.sha);
    expect(diff.text).toContain("+++ b/c.txt");
    expect(diff.text).not.toContain("b.txt");
    await expect(readCommitDiff(root, "HEAD")).rejects.toThrow();
    expect((await readCommitDiff(root, summary.commits[0]!.sha.slice(0, 7))).text).toBe(diff.text);
    await expect(readCommitDiff(root, "1234567")).rejects.toThrow("이 저장소에 없는 커밋입니다.");
    await expect(readCommitDiff(root, "--output=x")).rejects.toThrow();
  });

  it("offers the template of the base branch as the text of a new PR, or the text of the only commit", async () => {
    const source = join(base, "template.git"), mine = join(base, "template-mine");
    const save = (path: string, text: string, ...message: string[]) => {
      mkdirSync(dirname(join(mine, path)), { recursive: true });
      writeFileSync(join(mine, path), text);
      gitIn(mine, "add", ".");
      gitIn(mine, "commit", "-q", ...message.flatMap((part) => ["-m", part]));
    };
    const offered = async (run = noPullRequest) => {
      clearPullRequestCache();
      const summary = await readBranchSummary(mine, true, run);
      if (!summary.ok) throw new Error(summary.message);
      return summary.newPullRequestBody;
    };
    gitIn(base, "init", "-q", "--bare", "-b", "main", source);
    gitIn(base, "clone", "-q", source, mine);
    gitIn(mine, "config", "core.autocrlf", "false");
    gitIn(mine, "checkout", "-q", "-b", "main");
    save("a.txt", "a", "init");
    gitIn(mine, "push", "-q", "-u", "origin", "main");
    gitIn(mine, "remote", "set-url", "origin", "https://github.com/sample/widgets.git");
    gitIn(mine, "checkout", "-q", "-b", "feat/x");
    save("b.txt", "b", "feat: b", "까닭: 느렸다.\n\nFixes: #12", "Co-Authored-By: Someone <s@example.invalid>");
    expect(await offered()).toBe("까닭: 느렸다.\n\nFixes: #12");
    save("c.txt", "c", "feat: c", "둘째");
    expect(await offered()).toBeUndefined();

    gitIn(mine, "checkout", "-q", "main");
    save("docs/pull_request_template.md", "docs", "docs");
    save(".github/PULL_REQUEST_TEMPLATE.md", "## 무엇을\r\n\r\n## 확인 ✅\r\n", "template");
    gitIn(mine, "update-ref", "refs/remotes/origin/main", "main");
    gitIn(mine, "checkout", "-q", "feat/x");
    expect(await offered()).toBe("## 무엇을\n\n## 확인 ✅");
    // PR 을 만들 때 거절할 만큼 긴 양식은 넣지 않는다.
    gitIn(mine, "checkout", "-q", "main");
    save(".github/PULL_REQUEST_TEMPLATE.md", "x".repeat(60_001), "too long");
    gitIn(mine, "update-ref", "refs/remotes/origin/main", "main");
    gitIn(mine, "checkout", "-q", "feat/x");
    expect(await offered()).toBeUndefined();
    const open: GhRunner = async () => JSON.stringify([{ number: 1, title: "t", url: "https://github.com/sample/widgets/pull/1", state: "OPEN", baseRefName: "main" }]);
    expect(await offered(open)).toBeUndefined();
  });

  it("counts every commit that was not pushed when the list is cut", async () => {
    const own = mkdtempSync(join(base, "long-"));
    const run = (...args: string[]) => gitIn(own, ...args);
    run("init", "-q", "-b", "main");
    run("commit", "-q", "--allow-empty", "-m", "start");
    run("update-ref", "refs/remotes/origin/main", "HEAD");
    run("symbolic-ref", "HEAD", "refs/heads/feat/long");
    // 원격에 있는 3개와 없는 101개이다.
    const commit = (index: number) => `commit refs/heads/feat/long\ncommitter Sample <sample@example.com> ${1_700_000_000 + index} +0000\ndata 4\nmine\n${index === 0 ? "from refs/heads/main^0\n" : ""}`;
    const stream = Array.from({ length: 104 }, (_, index) => `${commit(index)}\n${index === 2 ? "reset refs/remotes/origin/feat/long\nfrom refs/heads/feat/long\n\n" : ""}`).join("");
    execFileSync("git", ["fast-import", "--quiet", "--force"], { cwd: own, input: stream, windowsHide: true });
    const summary = await readBranchSummary(own, false, noPullRequest);
    expect(summary).toMatchObject({ ok: true, truncated: true, distance: { ahead: 104, behind: 0, unpushed: 101 } });
    run("update-ref", "-d", "refs/remotes/origin/feat/long");
    expect(await readBranchSummary(own, false, noPullRequest)).toMatchObject({ distance: { ahead: 104, unpushed: 104 } });
  });

  it("says how far the base moved and which files would conflict, without touching the folder", async () => {
    const own = mkdtempSync(join(base, "behind-"));
    const run = (...args: string[]) => gitIn(own, ...args);
    const write = (path: string, text: string) => { writeFileSync(join(own, path), text); run("add", "."); run("commit", "-q", "-m", path); };
    const distance = async () => { const summary = await readBranchSummary(own, false, noPullRequest); return summary.ok ? summary.distance : null; };
    const behind = async () => { const summary = await readBranchSummary(own, false, noPullRequest); return summary.ok ? summary.behind : null; };
    run("init", "-q", "-b", "main");
    write("같은 파일.txt", "one\n");
    write("other.txt", "one\n");
    run("update-ref", "refs/remotes/origin/main", "HEAD");
    run("checkout", "-q", "-b", "feat/x");
    write("같은 파일.txt", "mine\n");
    expect(await behind(), "the base did not move").toBeUndefined();
    expect(await distance()).toEqual({ ahead: 1, behind: 0, unpushed: 1 });
    run("checkout", "-q", "main");
    write("other.txt", "two\n");
    run("update-ref", "refs/remotes/origin/main", "HEAD");
    run("checkout", "-q", "feat/x");
    expect(await behind()).toEqual({ count: 1 });
    run("checkout", "-q", "main");
    write("같은 파일.txt", "theirs\n");
    run("update-ref", "refs/remotes/origin/main", "HEAD");
    run("checkout", "-q", "feat/x");
    run("config", "merge.custom.driver", "exit 1");
    expect(await distance()).toEqual({ ahead: 1, behind: 2, unpushed: 1 });
    expect(await behind(), "a merge program of the repository does not run").toEqual({ count: 2 });
    run("config", "--unset", "merge.custom.driver");
    // 합쳐 보다가 실패했다. 다음에 다시 합쳐 본다.
    const tree = run("rev-parse", "origin/main^{tree}").trim(), object = join(own, ".git", "objects", tree.slice(0, 2), tree.slice(2));
    renameSync(object, `${object}.away`);
    expect(await behind()).toEqual({ count: 2 });
    renameSync(`${object}.away`, object);
    const state = () => run("status", "--porcelain=v2", "--branch") + run("count-objects");
    const before = state();
    expect(await behind()).toEqual({ count: 2, conflicts: ["같은 파일.txt"] });
    expect(state(), "the try leaves nothing in the repository").toBe(before);
    // 폴더의 이름이 두 갈래로 바뀌었다. 이 충돌에는 파일이 없다.
    run("checkout", "-q", "main");
    mkdirSync(join(own, "d"));
    for (const name of ["d/1", "d/2"]) write(name, `${name} ${"text ".repeat(40)}\n`);
    run("checkout", "-q", "-b", "feat/y");
    write("d/new", "new\n");
    run("checkout", "-q", "main");
    for (const [from, to] of [["d/1", "x"], ["d/2", "y"]] as const) { mkdirSync(join(own, to)); run("mv", from, to); }
    run("commit", "-q", "-m", "split");
    run("update-ref", "refs/remotes/origin/main", "HEAD");
    run("checkout", "-q", "feat/y");
    expect(await behind()).toEqual({ count: 1, conflicts: [] });
    const local = await readBranchSummary(own, false, noPullRequest, true);
    expect(local.ok && local.behind, "a local-only read writes nothing").toBeUndefined();
  });

  it("asks gh for the PR of the remote branch and compares against the PR base", async () => {
    git("remote", "set-url", "origin", "https://github.com/sample/widgets.git");
    git("update-ref", "refs/remotes/origin/release", "HEAD~1");
    const calls: string[][] = [];
    const run: GhRunner = async (args) => {
      if (args[0] === "api") {
        expect(args.slice(4)).toEqual(["-f", "owner=sample", "-f", "name=widgets", "-f", "branch=feat/x"]);
        return JSON.stringify({ data: { repository: { pullRequests: { nodes: [{ number: 7, reviewThreads: { nodes: [{ isResolved: false }, { isResolved: true }, { isResolved: false }] } }] } } } });
      }
      calls.push(args);
      return JSON.stringify([
        { number: 7, title: "Add x", url: "https://github.com/sample/widgets/pull/7", state: "OPEN", isDraft: true, baseRefName: "release", headRefOid: "a".repeat(40), statusCheckRollup: [{ status: "COMPLETED", conclusion: "FAILURE" }], mergeable: "CONFLICTING" },
      ]);
    };

    const summary = await readBranchSummary(root, false, run);
    expect(calls).toEqual([["pr", "list", "--repo", "sample/widgets", "--head=feat/x", "--state", "all", "--limit", "5", "--json", "number,title,url,state,isDraft,baseRefName,headRefOid,statusCheckRollup,isCrossRepository,mergeable,mergeStateStatus,updatedAt"]]);
    expect(summary).toMatchObject({
      ok: true,
      repository: "sample/widgets",
      base: "origin/release",
      headOid: git("rev-parse", "HEAD").trim(),
      pullRequest: { number: 7, title: "Add x", state: "OPEN", isDraft: true, baseBranch: "release", headOid: "a".repeat(40), checks: "FAILURE", conflict: true, openComments: 2 },
      pullRequestError: null,
    });
    if (!summary.ok) return;
    // 기준이 PR 의 대상 브랜치이므로 그 뒤의 커밋 하나만 나온다.
    expect(summary.commits.map((item) => item.subject)).toEqual(["feat: local only"]);

    // 같은 브랜치의 PR 은 잠깐 저장한다. fresh 이면 다시 묻는다.
    await readBranchSummary(root, false, run);
    expect(calls).toHaveLength(1);
    await readBranchSummary(root, true, run);
    expect(calls).toHaveLength(2);

    // gh 가 실패하면 마지막 PR 과 그 기준을 쓴다. git 의 상태는 새것이다.
    git("update-ref", "refs/remotes/origin/feat/x", "HEAD");
    const offline = await readBranchSummary(root, true, async () => { throw new Error("offline"); });
    git("update-ref", "refs/remotes/origin/feat/x", "HEAD~1");
    expect(offline).toMatchObject({ ok: true, base: "origin/release", hasUnpushedCommits: false, commits: [{ subject: "feat: local only", pushed: true }],
      pullRequest: { number: 7, checks: "FAILURE" }, pullRequestError: "offline" });
  });

  it("remembers the PR of the read that started last, and nothing that started before the PR changed", async () => {
    git("remote", "set-url", "origin", "https://github.com/sample/widgets.git");
    const answers: Array<(conclusion: string) => void> = [];
    // 의견의 수를 읽지 못해도 PR 은 보인다.
    const slow: GhRunner = (args) => args[0] === "api" ? Promise.reject(new Error("no comments")) : new Promise((resolve) => answers.push((conclusion) => resolve(JSON.stringify([
      { number: 7, url: "https://github.com/sample/widgets/pull/7", state: "OPEN", baseRefName: "main", statusCheckRollup: [{ status: conclusion ? "COMPLETED" : "IN_PROGRESS", conclusion }] }]))));
    const started = async (count: number) => { while (answers.length < count) await new Promise((resolve) => setTimeout(resolve, 5)); };
    const checks = async () => {
      const summary = await readBranchSummary(root, true, async () => { throw new Error("offline"); });
      return summary.ok && summary.pullRequest?.checks;
    };
    const first = readBranchSummary(root, true, slow);
    await started(1);
    const second = readBranchSummary(root, true, slow);
    await started(2);
    answers[1]!("SUCCESS");
    await second;
    answers[0]!("");
    await first;
    expect(await checks()).toBe("SUCCESS");

    const before = readBranchSummary(root, true, slow);
    await started(3);
    clearPullRequestCache();
    answers[2]!("SUCCESS");
    await before;
    expect(await checks()).toBeUndefined();
  });

  it("reads local Git history without running gh for a configured GitHub remote", async () => {
    git("remote", "set-url", "origin", "https://github.com/sample/widgets.git");
    let calls = 0;
    const run: GhRunner = async () => { calls++; return "[]"; };
    const summary = await readBranchSummary(root, true, run, true);
    expect(calls).toBe(0);
    expect(summary).toMatchObject({ ok: true, repository: "sample/widgets", pullRequest: null, pullRequestError: null });
  });

  it("falls back to the default branch when the PR base is not fetched", async () => {
    const run: GhRunner = async () => JSON.stringify([{ number: 8, url: "https://github.com/sample/widgets/pull/8", state: "OPEN", baseRefName: "not-fetched" }]);
    const summary = await readBranchSummary(root, false, run);
    expect(summary).toMatchObject({ ok: true, base: "origin/main", pullRequest: { number: 8 } });
  });

  it("keeps the commits when gh fails and falls back to the default branch", async () => {
    const failing: GhRunner = async () => {
      throw new Error("gh 를 실행할 수 없습니다");
    };
    const summary = await readBranchSummary(root, false, failing);
    expect(summary).toMatchObject({ ok: true, base: "origin/main", pullRequest: null, pullRequestError: "gh 를 실행할 수 없습니다" });
    if (!summary.ok) return;
    expect(summary.commits).toHaveLength(2);
  });

  it("uses the branch that a new branch was created from as the base, and looks for the PR of the new branch", async () => {
    // 이 저장소의 흐름이다: `git worktree add -b <새 브랜치> <path> origin/<기준>`. upstream 은 기준 브랜치이다.
    git("update-ref", "refs/remotes/origin/develop", "HEAD~1");
    git("checkout", "-q", "-b", "from-develop", "--track", "origin/develop");
    git("cherry-pick", "feat/x");
    const calls: string[][] = [];
    const summary = await readBranchSummary(root, false, async (args) => {
      calls.push(args);
      return "[]";
    });
    expect(calls[0]).toContain("--head=from-develop");
    expect(summary).toMatchObject({ ok: true, branch: "from-develop", remoteBranch: null, base: "origin/develop" });
    if (!summary.ok) return;
    expect(summary.commits.map((item) => [item.subject, item.pushed])).toEqual([["feat: local only", false]]);

    // push 하면 upstream 은 자기 원격 브랜치가 된다. 기준은 그대로이다.
    git("update-ref", "refs/remotes/origin/from-develop", "HEAD");
    git("branch", "-q", "--set-upstream-to=origin/from-develop");
    expect(await readBranchSummary(root, true, noPullRequest)).toMatchObject({ ok: true, remoteBranch: "origin/from-develop", base: "origin/develop" });
  });

  it("finds the folder that has the branch of the PR", async () => {
    const pull = (change: object): GhRunner => async () => JSON.stringify({ data: { repository: { pullRequest: { url: "https://github.com/sample/widgets/pull/7", title: "t", headRefName: "feat/x", ...change } } } });
    const read = (cwd: string | null, change = {}) => readReviewPrompt("https://github.com/sample/widgets/pull/7", cwd, pull(change));
    expect((await read(root)).folder).toBeNull();
    const other = join(base, "other tree");
    git("worktree", "add", "-q", other, "feat/x");
    const found = await read(root);
    expect(found.folder && realpathSync(found.folder)).toBe(realpathSync(other));
    expect(found.text).toContain("\n브랜치: feat/x\n\n");
    // 포크의 브랜치는 이름만 같다.
    for (const unknown of [await read(root, { isCrossRepository: true }), await read(null)]) expect(unknown).toEqual({ folder: null, text: found.text });
    rmSync(other, { recursive: true, force: true, maxRetries: 5 });
    expect((await read(root)).folder, "a deleted folder").toBeNull();
    git("worktree", "prune");
  });

  it("uses the usual base of the recent PRs when the branch does not know where it came from", async () => {
    git("remote", "set-url", "origin", "https://github.com/sample/usual.git");
    git("checkout", "-q", "-b", "from-commit", git("rev-parse", "HEAD").trim());
    let recentReads = 0;
    const run: GhRunner = async (args) => {
      if (!args.includes("baseRefName")) return "[]";
      recentReads += 1;
      return JSON.stringify(["main", "develop", "develop"].map((baseRefName) => ({ baseRefName })));
    };
    expect(await readBranchSummary(root, true, run)).toMatchObject({ ok: true, base: "origin/develop" });
    await readBranchSummary(root, true, run);
    expect(recentReads).toBe(1);

    // 만든 원격 브랜치가 지워졌으면 최근 PR 의 대상을 쓴다.
    git("update-ref", "refs/remotes/origin/gone", "HEAD");
    git("checkout", "-q", "-b", "from-gone", "--no-track", "origin/gone");
    expect(await readBranchSummary(root, true, run)).toMatchObject({ ok: true, base: "origin/gone" });
    git("update-ref", "-d", "refs/remotes/origin/gone");
    expect(await readBranchSummary(root, true, run)).toMatchObject({ ok: true, base: "origin/develop" });

    // 많이 쓰는 대상 자신에서 만드는 PR 은 기본 브랜치로 간다.
    git("checkout", "-q", "-b", "develop", git("rev-parse", "HEAD").trim());
    expect(await readBranchSummary(root, true, run)).toMatchObject({ ok: true, branch: "develop", base: "origin/main" });

    // PR 이 없는 저장소에도 다시 묻지 않는다.
    git("remote", "set-url", "origin", "https://github.com/sample/empty.git");
    let emptyReads = 0;
    const none: GhRunner = async (args) => { if (args.includes("baseRefName")) emptyReads += 1; return "[]"; };
    await readBranchSummary(root, true, none);
    await readBranchSummary(root, true, none);
    expect(emptyReads).toBe(1);
    git("remote", "set-url", "origin", "https://github.com/sample/widgets.git");
  });

  it("does not guess the push state without a branch or after the PR is merged", async () => {
    git("checkout", "-q", "-b", "merged-away", "feat/x");
    const merged: GhRunner = async () => JSON.stringify([{ number: 3, url: "https://github.com/sample/widgets/pull/3", state: "MERGED", baseRefName: "main" }]);
    const summary = await readBranchSummary(root, false, merged);
    expect(summary).toMatchObject({ ok: true, remoteBranch: null, pullRequest: { state: "MERGED" } });
    if (!summary.ok) return;
    expect(summary.commits.map((item) => item.pushed)).toEqual([null, null]);

    git("checkout", "-q", "--detach");
    let asked = false;
    const detached = await readBranchSummary(root, false, async () => {
      asked = true;
      return "[]";
    });
    expect(detached).toMatchObject({ ok: true, branch: null, pullRequest: null });
    expect(asked).toBe(false);
    if (!detached.ok) return;
    expect(detached.commits.map((item) => item.pushed)).toEqual([null, null]);
  });

  it("finds origin/main when origin/HEAD is not set, and reads a subject with odd characters", async () => {
    git("checkout", "-q", "feat/x");
    git("remote", "set-head", "origin", "--delete");
    git("commit", "-q", "--allow-empty", "-m", "odd \x1f subject \x1e here");
    const summary = await readBranchSummary(root, false, noPullRequest);
    expect(summary).toMatchObject({ ok: true, base: "origin/main" });
    if (!summary.ok) return;
    expect(summary.commits.map((item) => item.subject)).toEqual(["odd \x1f subject \x1e here", "feat: local only", "feat: pushed"]);
  });

  it("reports a folder that is not a git repository", async () => {
    const plain = mkdtempSync(join(tmpdir(), "akra-plain-"));
    try {
      expect(await readBranchSummary(plain, false, noPullRequest)).toEqual({ ok: false, message: "이 폴더는 Git 저장소가 아닙니다." });
    } finally {
      rmSync(plain, { recursive: true, force: true, maxRetries: 5 });
    }
  });

  it("observes the branch push state beyond the commit display limit", async () => {
    const parent = git("rev-parse", "refs/remotes/origin/main").trim();
    const history = Array.from({ length: 101 }, (_, index) =>
      `commit refs/heads/long-history\ncommitter Tester <t@example.invalid> 1700000000 +0000\ndata 5\nentry\n${index === 0 ? `from ${parent}\n` : ""}\n`).join("");
    execFileSync("git", ["fast-import", "--quiet"], { cwd: root, input: history });
    git("update-ref", "refs/remotes/origin/long-history", "refs/heads/long-history");
    git("checkout", "-q", "long-history");
    const summary = await readBranchSummary(root, false, noPullRequest);
    expect(summary).toMatchObject({ ok: true, truncated: true, hasUnpushedCommits: false });
    if (summary.ok) expect(summary.commits).toHaveLength(100);
    git("update-ref", "refs/remotes/origin/long-history", "HEAD~1");
    expect(await readBranchSummary(root, false, noPullRequest)).toMatchObject({ ok: true, truncated: true, hasUnpushedCommits: true });
  });
});

describe("GitHub repository of a folder", () => {
  it("reads owner/name from origin, and null without a GitHub origin or a repository", async () => {
    const folder = mkdtempSync(join(tmpdir(), "akra-origin-"));
    try {
      const git = (...args: string[]) => execFileSync("git", ["-c", "core.fsmonitor=false", ...args], { cwd: folder, encoding: "utf8" });
      expect(await readGitHubRepository(folder)).toBeNull();
      git("init", "-q");
      expect(await readGitHubRepository(folder)).toBeNull();
      git("remote", "add", "origin", "git@github.com:Sample/Widgets.git");
      expect(await readGitHubRepository(folder)).toBe("Sample/Widgets");
      git("remote", "set-url", "origin", "https://gitlab.com/sample/widgets.git");
      expect(await readGitHubRepository(folder)).toBeNull();
    } finally {
      rmSync(folder, { recursive: true, force: true, maxRetries: 5 });
    }
  });

  it("rejects a relative path", async () => {
    await expect(readGitHubRepository("relative/path")).rejects.toThrow("절대 경로");
  });
});
