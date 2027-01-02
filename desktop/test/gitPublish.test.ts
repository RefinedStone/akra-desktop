// push 와 PR 만들기이다 (R10). 실제 git 저장소(로컬 bare 원격)와 가짜 gh 로 시험한다. 네트워크를 쓰지 않는다.
import { execFileSync } from "node:child_process";
import { chmodSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterAll, describe, expect, it, vi } from "vitest";

import { readBranchSummary } from "../src/main/gitBranch";
import * as gitStatus from "../src/main/gitStatus";
import { executePullRequest, executePush, fastForward, fetchOrigin, planPullRequest, planPush, readFetchedAt } from "../src/main/gitPublish";
import { type GhRunner, GhTimeoutError } from "../src/main/githubService";
import { canCreatePullRequest, canPush, initialPullRequestDraft, type LoadedSummary } from "../src/renderer/conversation/branchPublish";

describe("push and create a PR", () => {
  const base = mkdtempSync(join(tmpdir(), "akra-publish-"));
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
  const draft = { title: "Add x", body: "- one\n- two", base: "main", draft: false };
  const login: GhRunner = async () => "sample-user\n";

  it("pushes the current branch to the branch of the same name and sets the upstream", async () => {
    gitIn(base, "init", "-q", "--bare", "-b", "main", "remote.git");
    gitIn(base, "clone", "-q", remote, "work");
    git("checkout", "-q", "-b", "main");
    commit("a.txt", "init");
    git("push", "-q", "-u", "origin", "main");
    // 이 저장소의 흐름이다: 새 브랜치의 upstream 은 기준 브랜치이다. push 는 같은 이름의 브랜치로 가야 한다.
    git("checkout", "-q", "-b", "feat/x", "--track", "origin/main");
    commit("b.txt", "feat: one");

    const planned = await planPush(root);
    expect(planned).toMatchObject({ ok: true, plan: { branch: "feat/x" } });
    if (!planned.ok) return;
    expect(planned.plan.remoteUrl).toContain("remote.git");
    expect(await executePush(planned.plan)).toEqual({ ok: true, url: null });

    expect(gitIn(remote, "rev-parse", "refs/heads/feat/x").trim()).toBe(git("rev-parse", "HEAD").trim());
    expect(gitIn(remote, "rev-parse", "refs/heads/main").trim()).toBe(git("rev-parse", "HEAD~1").trim());
    expect(git("rev-parse", "--abbrev-ref", "@{upstream}").trim()).toBe("origin/feat/x");
    const summary = await readBranchSummary(root, true, async () => "[]");
    expect(summary).toMatchObject({ ok: true, remoteBranch: "origin/feat/x" });
    if (summary.ok) expect(summary.commits.map((item) => item.pushed)).toEqual([true]);
  });

  // git 은 pre-push hook 의 표준 출력만 stderr 로 옮기지 않는다. lint 와 시험은 까닭을 거기에 쓴다.
  it("shows what a refusing hook printed, and never takes a long output for a push", async () => {
    const source = join(base, "hook.git"), mine = join(base, "hook-mine");
    gitIn(base, "init", "-q", "--bare", "-b", "main", source);
    gitIn(base, "clone", "-q", source, mine);
    gitIn(mine, "checkout", "-q", "-b", "feat/hook");
    gitIn(mine, "config", "core.hooksPath", ".git/hooks");
    gitIn(mine, "commit", "-q", "--allow-empty", "-m", "one");
    const hook = (body: string) => {
      writeFileSync(join(mine, ".git/hooks/pre-push"), `#!/bin/sh\n${body}\n`);
      chmodSync(join(mine, ".git/hooks/pre-push"), 0o755);
    };
    const push = async () => {
      const planned = await planPush(mine);
      if (!planned.ok) throw new Error(planned.message);
      return executePush(planned.plan);
    };
    const pushed = () => gitIn(source, "for-each-ref", "--format=%(refname:short)").trim();
    const long = "i=0; while [ $i -lt 2000 ]; do echo '시험 하나가 통과했습니다 ........................................'; i=$((i+1)); done";

    hook("echo 'lint: a.txt:1 is wrong'\nexit 1");
    const refused = await push();
    expect(refused).toMatchObject({ ok: false });
    if (!refused.ok) expect(refused.message).toMatch(/^lint: a\.txt:1 is wrong\n[\s\S]*failed to push some refs/);
    hook(`${long}\necho 'test: 1 failed'\nexit 1`);
    const failed = await push();
    expect(failed).toMatchObject({ ok: false });
    if (!failed.ok) expect(failed.message).toMatch(/통과했습니다[\s\S]*test: 1 failed\n[\s\S]*failed to push some refs/);
    expect(pushed()).toBe("");
    // hook 의 시험이 git 의 거절 문구를 쓴다. git 의 답은 종료 코드이다.
    hook(`${long}\necho ' ! [rejected] feat/hook -> feat/hook (non-fast-forward)'`);
    expect(await push()).toEqual({ ok: true, url: null });
    expect(pushed()).toBe("feat/hook");
  }, 60_000);

  it("fetches only the remote branches of origin and says when that last succeeded", async () => {
    const source = join(base, "fetch.git"), other = join(base, "fetch-other"), mine = join(base, "fetch-mine"), space = join(base, "fetch-space");
    const tips = (cwd: string, ...names: string[]) => gitIn(cwd, "rev-parse", ...names).trim().split("\n");
    const publish = (message: string) => {
      gitIn(other, "commit", "-q", "--allow-empty", "-m", message);
      gitIn(other, "push", "-q", "origin", "HEAD:refs/heads/main");
      return tips(other, "HEAD")[0];
    };
    gitIn(base, "init", "-q", "--bare", "-b", "main", source);
    git("push", "-q", source, "HEAD:refs/heads/main");
    gitIn(base, "clone", "-q", source, other);
    gitIn(base, "clone", "-q", source, mine);
    expect(await readFetchedAt(mine)).toBe("unknown");
    // 사용자의 설정이 태그를 지우거나 가져오게 해도 태그는 그대로이다.
    for (const setting of [["fetch.prune", "true"], ["fetch.pruneTags", "true"], ["remote.origin.tagOpt", "--tags"]]) gitIn(mine, "config", ...setting);
    gitIn(mine, "tag", "mine");
    const later = publish("later");
    gitIn(other, "tag", "theirs");
    gitIn(other, "push", "-q", "origin", "theirs");
    const before = tips(mine, "HEAD")[0];
    expect(await fetchOrigin(mine)).toEqual({ ok: true });
    expect(tips(mine, "HEAD", "origin/main")).toEqual([before, later]);
    expect(gitIn(mine, "tag").trim()).toBe("mine");

    // 격리 공간에서 가져온 것도 같은 저장소의 원격 브랜치를 바꾼다. 다른 원격을 가져온 것은 세지 않는다.
    gitIn(mine, "worktree", "add", "-q", "-b", "space", space);
    expect(await fetchOrigin(space)).toEqual({ ok: true });
    const record = join(mine, ".git", "FETCH_HEAD"), spaceRecord = join(mine, ".git", "worktrees", "fetch-space", "FETCH_HEAD");
    utimesSync(record, 1_000, 1_000);
    utimesSync(spaceRecord, 5_000, 5_000);
    expect(await readFetchedAt(mine)).toBe(5_000);
    gitIn(mine, "remote", "add", "upstream", remote);
    gitIn(mine, "fetch", "-q", "upstream");
    expect(await readFetchedAt(mine), "a fetch of another remote does not refresh origin").toBe(5_000);

    // 실패한 fetch 는 기록을 비운다. 더 오래된 기록을 마지막이라고 말하지 않는다.
    gitIn(mine, "remote", "set-url", "origin", join(base, "gone.git"));
    expect(await fetchOrigin(space)).toMatchObject({ ok: false, message: expect.stringContaining("gone.git") });
    gitIn(mine, "remote", "set-url", "origin", source);
    expect(await readFetchedAt(mine)).toBe("unknown");

    // 로컬 브랜치에 바로 쓰는 설정으로는 가져오지 않는다.
    publish("latest");
    gitIn(mine, "config", "remote.origin.fetch", "+refs/heads/*:refs/heads/*");
    expect(await fetchOrigin(mine)).toMatchObject({ ok: false, message: expect.stringContaining("fetch 설정") });
    expect(tips(mine, "HEAD", "origin/main")).toEqual([before, later]);
    gitIn(mine, "remote", "set-url", "origin", "https://user:secret@example.invalid/team/app.git/");
    writeFileSync(record, `${later}\t\tbranch 'main' of https://example.invalid/team/app\n`);
    expect(typeof (await readFetchedAt(mine)), "git writes the address without the login").toBe("number");
    gitIn(mine, "remote", "remove", "origin");
    expect(await readFetchedAt(mine)).toBeNull();
  });

  it("says which commits only the remote branch has, and receives them when nothing is in the way", async () => {
    const source = join(base, "ahead.git"), other = join(base, "ahead-other"), mine = join(base, "ahead-mine");
    const write = (cwd: string, path: string, text: string) => writeFileSync(join(cwd, path), `${text}\n`);
    const save = (cwd: string, path: string, text: string, ...more: string[]) => {
      write(cwd, path, text);
      gitIn(cwd, "add", ".");
      gitIn(cwd, "commit", "-q", "-m", text, ...more);
    };
    const ahead = async (pulls = "[]") => {
      const summary = await readBranchSummary(mine, true, async () => pulls);
      if (!summary.ok) throw new Error(summary.message);
      return summary.remoteAhead;
    };
    const commits = (count: number, dropped = 0) => ({ kind: "commits", tip: tip(), count, dropped });
    const tip = () => gitIn(mine, "rev-parse", "origin/feat/x").trim();
    const receive = async (change = {}) => fastForward(mine, { branch: "feat/x", headOid: gitIn(mine, "rev-parse", "HEAD").trim(), tip: tip(), ...change });
    gitIn(base, "init", "-q", "--bare", "-b", "main", source);
    git("push", "-q", source, "HEAD:refs/heads/feat/x");
    gitIn(base, "clone", "-q", "-b", "feat/x", source, other);
    gitIn(base, "clone", "-q", "-b", "feat/x", source, mine);
    expect(await ahead()).toBeUndefined();

    // 원격이 앞서기만 했다.
    save(other, "shared.txt", "one");
    save(other, "shared.txt", "two");
    gitIn(other, "push", "-q");
    await fetchOrigin(mine);
    expect(await ahead()).toEqual(commits(2));
    // 화면이 본 브랜치나 커밋이 아니면 받지 않는다.
    for (const change of [{ branch: "main" }, { headOid: tip() }, { tip: "origin/feat/x" }]) expect(await receive(change)).toMatchObject({ ok: false });
    expect(await ahead()).toEqual(commits(2));
    write(mine, "shared.txt", "mine");
    expect(await receive()).toEqual({ ok: false, message: "커밋하지 않은 변경과 겹쳐서 받지 않았습니다: shared.txt" });
    rmSync(join(mine, "shared.txt"));
    // 이 설정이면 git 은 브랜치를 그대로 두고 파일만 바꾼 채 성공했다고 답한다.
    gitIn(mine, "config", "branch.feat/x.mergeOptions", "--squash");
    expect(await receive()).toEqual({ ok: true });
    gitIn(mine, "config", "--unset", "branch.feat/x.mergeOptions");
    expect(await ahead()).toBeUndefined();

    // 가져온 적이 없는 커밋 때문에 push 가 거절되면, 가져와서 무엇이 앞섰는지 보인다.
    save(other, "theirs.txt", "theirs");
    gitIn(other, "push", "-q");
    save(mine, "mine.txt", "mine");
    const planned = await planPush(mine);
    if (!planned.ok) throw new Error(planned.message);
    expect(await executePush(planned.plan)).toEqual({ ok: false, message: "origin 의 feat/x 에 이 브랜치에 없는 커밋이 있어서 올리지 않았습니다." });
    expect(await ahead()).toEqual(commits(1));
    expect(await receive()).toMatchObject({ ok: false });

    // 합쳐서 올린 뒤에 커밋을 다시 쓰면 원격에는 버린 커밋만 남는다.
    gitIn(mine, "rebase", "-q", "origin/feat/x");
    gitIn(mine, "push", "-q");
    save(mine, "mine.txt", "again", "--amend");
    expect(await ahead()).toEqual(commits(1, 1));
    // 끝의 커밋을 버리기만 해도 같다. 올릴 것이 없어도 받으면 되살아난다.
    gitIn(mine, "reset", "-q", "--hard", "origin/feat/x~1");
    expect(await ahead()).toEqual(commits(1, 1));
    // 버린 커밋 위에 다른 사람이 새 커밋을 올렸다.
    gitIn(other, "pull", "-q");
    save(other, "theirs.txt", "more");
    gitIn(other, "push", "-q");
    await fetchOrigin(mine);
    expect(await ahead()).toEqual(commits(2, 1));

    // push 하는 곳이 다르면 가져온 브랜치와 비교해서 막지 않는다.
    gitIn(mine, "remote", "set-url", "--push", "origin", remote);
    expect(await ahead()).toBeUndefined();
    gitIn(mine, "config", "--unset", "remote.origin.pushurl");
    // 이름을 바꿔 가져오면 `origin/feat/x` 는 다른 브랜치이다. 한 브랜치만 가져오거나 PR 도 가져오는 설정은 괜찮다.
    for (const [refspec, seen] of [["+refs/heads/other:refs/remotes/origin/feat/x", false], ["+refs/heads/feat/x:refs/remotes/origin/feat/x", true]] as const) {
      gitIn(mine, "config", "--replace-all", "remote.origin.fetch", refspec);
      gitIn(mine, "config", "--add", "remote.origin.fetch", "+refs/pull/*/head:refs/remotes/origin/pr/*");
      expect((await ahead()) !== undefined, refspec).toBe(seen);
    }

    // GitHub 의 PR 만 새 커밋을 안다.
    gitIn(mine, "remote", "set-url", "origin", "https://github.com/sample/widgets.git");
    const pull = (state: string, headRefOid: string) => JSON.stringify([{ number: 1, url: "https://github.com/sample/widgets/pull/1", state, headRefOid }]);
    expect(await ahead(pull("OPEN", "f".repeat(40)))).toEqual({ kind: "unfetched" });
    expect(await ahead(pull("MERGED", "f".repeat(40)))).toEqual(commits(2, 1));
    expect(await ahead(pull("OPEN", tip()))).toEqual(commits(2, 1));
  });

  it("requires fresh consent if the advertised push destination moved to another ancestor", async () => {
    const reviewRoot = join(base, "review-work");
    const destination = join(base, "reviewed.git");
    gitIn(base, "init", "-q", "--bare", destination);
    git("push", "-q", destination, "HEAD:refs/heads/feat/x");
    gitIn(base, "clone", "-q", "-b", "feat/x", destination, reviewRoot);
    const reviewed = await planPush(reviewRoot);
    if (!reviewed.ok) throw new Error(reviewed.message);
    const older = git("rev-parse", "HEAD~1").trim();
    gitIn(destination, "update-ref", "refs/heads/feat/x", older);
    // Normal Git would allow this fast-forward. The user's review, not Git's ancestry rule, must refuse it.
    expect((await executePush(reviewed.plan)).ok).toBe(false);
    expect(gitIn(destination, "rev-parse", "refs/heads/feat/x").trim()).toBe(older);
  });

  it("updates only the reviewed fast-forward even if either ref moves just before push", async () => {
    const destination = join(base, "atomic.git");
    const work = join(base, "atomic-work");
    const branch = "refs/heads/main";
    gitIn(base, "init", "-q", "--bare", "-b", "main", destination);
    gitIn(base, "clone", "-q", destination, work);
    const commit = (message: string) => gitIn(work, "commit", "-q", "--allow-empty", "-m", message);
    commit("ancestor");
    const ancestor = gitIn(work, "rev-parse", "HEAD").trim();
    commit("reviewed destination");
    gitIn(work, "push", "-qu", "origin", "main");
    const reviewed = gitIn(work, "rev-parse", "HEAD").trim();
    commit("reviewed source");
    gitIn(work, "branch", "--unset-upstream");
    const plan = await planPush(work);
    if (!plan.ok) throw new Error(plan.message);
    expect(plan.plan.observedRemoteCommit).toBe(reviewed);
    const realGit = gitStatus.runGit;
    // Schedule a second real writer after all checks, immediately before the actual Git transport.
    using command = vi.spyOn(gitStatus, "runGit");
    command.mockImplementation((cwd, args, limit, options) => {
      if (args.includes("push")) gitIn(destination, "update-ref", branch, ancestor, reviewed);
      return realGit(cwd, args, limit, options);
    });
    expect((await executePush(plan.plan)).ok).toBe(false);
    expect(gitIn(destination, "rev-parse", branch).trim()).toBe(ancestor);

    gitIn(destination, "update-ref", branch, reviewed, ancestor);
    // Local movement after validation must not substitute an unreviewed source for the pinned OID.
    command.mockImplementation((cwd, args, limit, options) => {
      if (args.includes("push")) gitIn(work, "update-ref", branch, ancestor, plan.plan.commit);
      return realGit(cwd, args, limit, options);
    });
    expect((await executePush(plan.plan)).ok).toBe(true);
    expect(gitIn(destination, "rev-parse", branch).trim()).toBe(plan.plan.commit);
    command.mockRestore();
    expect(gitIn(work, "rev-parse", "--abbrev-ref", "@{upstream}").trim()).toBe("origin/main");
    const diverged = await planPush(work);
    if (!diverged.ok) throw new Error(diverged.message);
    expect(diverged.plan.observedRemoteCommit).toBe(plan.plan.commit);
    expect(await executePush(diverged.plan)).toMatchObject({ ok: false, message: expect.stringContaining("이 브랜치에 없는 커밋이 있습니다") });
    // 확인한 커밋이 이 PC 에 없으면 비교하지 못한다. 원격에 다른 커밋이 있다고 하지 않는다.
    const unknown = { ...diverged.plan, observedRemoteCommit: "1".repeat(40) };
    expect(await executePush(unknown)).toMatchObject({ ok: false, message: expect.stringContaining("비교하지 못해서") });
    expect(gitIn(destination, "rev-parse", branch).trim()).toBe(plan.plan.commit);
  });

  it("does not publish annotated tags when push.followTags is enabled", async () => {
    git("tag", "-a", "local-only", "-m", "Local tag");
    git("config", "push.followTags", "true");
    try {
      const planned = await planPush(root);
      if (!planned.ok) throw new Error(planned.message);
      expect((await executePush(planned.plan)).ok).toBe(true);
      expect(gitIn(remote, "for-each-ref", "--format=%(refname)", "refs/tags")).toBe("");
    } finally {
      git("config", "--unset", "push.followTags");
    }
  });

  it("does not overwrite a remote branch that is ahead", async () => {
    const other = join(base, "other");
    gitIn(base, "clone", "-q", "-b", "feat/x", remote, "other");
    writeFileSync(join(other, "theirs.txt"), "theirs\n");
    gitIn(other, "add", ".");
    gitIn(other, "commit", "-q", "-m", "theirs");
    gitIn(other, "push", "-q");
    const theirs = gitIn(remote, "rev-parse", "refs/heads/feat/x").trim();
    commit("c.txt", "feat: two");

    const planned = await planPush(root);
    if (!planned.ok) throw new Error(planned.message);
    const result = await executePush(planned.plan);
    expect(result.ok).toBe(false);
    expect(gitIn(remote, "rev-parse", "refs/heads/feat/x").trim()).toBe(theirs);
  });

  it("shows the push URL rather than the fetch URL", async () => {
    git("config", "remote.origin.pushurl", "https://github.com/sample/publish.git");
    try {
      const planned = await planPush(root);
      expect(planned).toMatchObject({ ok: true, plan: { remoteUrl: "https://github.com/sample/publish.git" } });
      git("config", "--add", "remote.origin.pushurl", "https://github.com/sample/second.git");
      expect((await planPush(root)).ok).toBe(false);
    } finally {
      git("config", "--unset-all", "remote.origin.pushurl");
    }
  });

  it("refuses a push when its destination changes during confirmation", async () => {
    const unexpected = join(base, "unexpected.git");
    gitIn(base, "init", "-q", "--bare", unexpected);
    const planned = await planPush(root);
    if (!planned.ok) throw new Error(planned.message);
    git("config", "remote.origin.pushurl", unexpected);
    try {
      expect((await executePush(planned.plan)).ok).toBe(false);
      expect(gitIn(unexpected, "for-each-ref", "--format=%(refname)", "refs/heads")).toBe("");
    } finally {
      git("config", "--unset-all", "remote.origin.pushurl");
    }
  });

  it("refuses to push without a branch or without origin", async () => {
    git("checkout", "-q", "--detach");
    expect((await planPush(root)).ok).toBe(false);
    git("checkout", "-q", "feat/x");
    const lonely = mkdtempSync(join(tmpdir(), "akra-lonely-"));
    try {
      gitIn(lonely, "init", "-q", "-b", "main");
      expect(await planPush(lonely)).toEqual({ ok: false, message: "원격 저장소 origin 이 없습니다." });
    } finally {
      rmSync(lonely, { recursive: true, force: true, maxRetries: 5 });
    }
  });

  it("refuses a PR for a wrong draft, a repository that is not on GitHub, and commits that are not pushed", async () => {
    // 지금 원격은 로컬 폴더이다.
    expect(await planPullRequest(root, draft, login)).toEqual({ ok: false, message: "origin 이 GitHub 저장소가 아닙니다." });
    git("remote", "set-url", "origin", "https://github.com/sample/widgets.git");

    for (const wrong of [{ ...draft, title: " " }, { ...draft, title: "two\nlines" }, { ...draft, base: "--delete" }, { ...draft, base: "a b" }, { ...draft, body: 1 }, null]) {
      expect((await planPullRequest(root, wrong, login)).ok).toBe(false);
    }
    expect(await planPullRequest(root, { ...draft, base: "feat/x" }, login)).toEqual({ ok: false, message: "대상 브랜치가 현재 브랜치와 같습니다." });
    // "feat: two" 는 원격이 거절해서 아직 push 하지 않았다.
    expect(await planPullRequest(root, draft, login)).toEqual({ ok: false, message: "push 하지 않은 커밋이 1개 있습니다. 먼저 push 하세요." });

    git("checkout", "-q", "-b", "never-pushed");
    expect(await planPullRequest(root, draft, login)).toEqual({ ok: false, message: "이 브랜치는 아직 push 하지 않았습니다. 먼저 push 하세요." });
    git("checkout", "-q", "feat/x");
  });

  it("creates the PR with gh outside the repository and returns its address", async () => {
    // 원격 브랜치와 같게 만든다.
    git("update-ref", "refs/remotes/origin/feat/x", "HEAD");
    const failing: GhRunner = async () => {
      throw new Error("gh auth login 이 필요합니다");
    };
    expect(await planPullRequest(root, draft, failing)).toEqual({ ok: false, message: "gh auth login 이 필요합니다" });

    const planned = await planPullRequest(root, { ...draft, title: "  Add x  ", draft: true }, login);
    expect(planned).toEqual({ ok: true, plan: { repository: "sample/widgets", branch: "feat/x", base: "main", title: "Add x", body: "- one\n- two", draft: true, login: "sample-user" } });
    if (!planned.ok) return;

    const calls: Array<{ args: string[]; stdin: string | undefined }> = [];
    const run: GhRunner = async (args, stdin) => {
      calls.push({ args, stdin });
      return "Creating pull request for feat/x into main in sample/widgets\n\nhttps://github.com/sample/widgets/pull/12\n";
    };
    expect(await executePullRequest(planned.plan, run)).toEqual({ ok: true, url: "https://github.com/sample/widgets/pull/12" });
    expect(calls).toEqual([
      { args: ["pr", "create", "--repo", "sample/widgets", "--head=feat/x", "--base=main", "--title=Add x", "--body-file", "-", "--draft"], stdin: "- one\n- two" },
    ]);

    // 긴 본문도 명령행에 들어가지 않는다. Windows 의 명령행 한도는 32,767자이다.
    const long = await planPullRequest(root, { ...draft, body: "가".repeat(60_000) }, login);
    if (!long.ok) throw new Error(long.message);
    await executePullRequest(long.plan, run);
    expect(calls[1]?.stdin).toHaveLength(60_000);
    expect(calls[1]?.args.join(" ").length).toBeLessThan(200);

    const rejected: GhRunner = async () => {
      throw new Error("a pull request for branch feat/x already exists");
    };
    expect(await executePullRequest(planned.plan, rejected)).toEqual({ ok: false, message: "a pull request for branch feat/x already exists" });

    // 시간 초과는 실패가 아니다. GitHub 이 PR 을 만들었을 수 있으므로 저장한 "PR 없음" 도 버린다.
    const list = vi.fn<GhRunner>(async () => "[]");
    await readBranchSummary(root, false, list);
    const slow = await executePullRequest(planned.plan, async () => { throw new GhTimeoutError("gh 가 120초 안에 끝나지 않았습니다."); });
    expect(slow).toEqual({ ok: false, unconfirmed: true, message: expect.stringContaining("GitHub 에서 확인") });
    await readBranchSummary(root, false, list);
    expect(list.mock.calls.filter(([args]) => args[0] === "pr")).toHaveLength(2);
  });
});

describe("when the panel offers push and a new PR", () => {
  const commit = (subject: string, pushed: boolean | null) => ({ sha: subject, shortSha: subject, subject, author: "a", committedAt: 0, pushed });
  const summary = (fields: Partial<LoadedSummary>): LoadedSummary => ({
    ok: true,
    branch: "feat/x",
    remoteBranch: "origin/feat/x",
    repository: "sample/widgets",
    base: "origin/main",
    commits: [commit("second", true), commit("first", true)],
    truncated: false,
    pullRequest: null,
    pullRequestError: null,
    ...fields,
  });
  const pull = (state: "OPEN" | "MERGED" | "CLOSED") => ({ number: 1, title: "t", url: "u", state, isDraft: false, baseBranch: "main", checks: null });

  it("offers push only for commits that are known to be unpushed", () => {
    expect(canPush(summary({}))).toBe(false);
    expect(canPush(summary({ commits: [commit("new", false), commit("first", true)] }))).toBe(true);
    expect(canPush(summary({ commits: [commit("unknown", null)] }))).toBe(false);
    expect(canPush(summary({ branch: null, commits: [commit("new", false)] }))).toBe(false);
  });

  it("offers a new PR after everything is pushed and no PR is open", () => {
    expect(canCreatePullRequest(summary({}))).toBe(true);
    expect(canCreatePullRequest(summary({ pullRequest: pull("OPEN") }))).toBe(false);
    expect(canCreatePullRequest(summary({ pullRequest: pull("MERGED") }))).toBe(true);
    expect(canCreatePullRequest(summary({ headOid: "same", pullRequest: { ...pull("MERGED"), headOid: "same" } }))).toBe(false);
    expect(canCreatePullRequest(summary({ headOid: "new", pullRequest: { ...pull("MERGED"), headOid: "old" } }))).toBe(true);
    expect(canCreatePullRequest(summary({ pullRequest: pull("CLOSED") }))).toBe(true);
    expect(canCreatePullRequest(summary({ commits: [commit("new", false)] }))).toBe(false);
    expect(canCreatePullRequest(summary({ commits: [] }))).toBe(false);
    expect(canCreatePullRequest(summary({ remoteBranch: null }))).toBe(false);
    expect(canCreatePullRequest(summary({ repository: null }))).toBe(false);
    expect(canCreatePullRequest(summary({ base: null }))).toBe(false);
  });

  it("fills the form from the commits, oldest first", () => {
    expect(initialPullRequestDraft(summary({}))).toEqual({ title: "first", body: "- first\n- second", base: "main" });
    expect(initialPullRequestDraft(summary({ commits: [commit("only", true)], base: "origin/release/1.x" }))).toEqual({ title: "only", body: "", base: "release/1.x" });
    expect(initialPullRequestDraft(summary({ newPullRequestBody: "## 까닭" })).body).toBe("## 까닭");
  });
});
