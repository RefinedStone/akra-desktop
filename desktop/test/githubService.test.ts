import { EventEmitter } from "node:events";
import { PassThrough } from "node:stream";

import { describe, expect, it, vi } from "vitest";

const { spawn } = vi.hoisted(() => ({ spawn: vi.fn() }));
vi.mock("node:child_process", () => ({ spawn }));

import {
  ghFailure,
  GhTimeoutError,
  parseProjectPage,
  parseProjectRef,
  parsePullRequestUrl,
  parseSummary,
  readGitHubSummary,
  readProject,
  readReviewPrompt,
  reviewPrompt,
  runGh,
  runGhWrite,
} from "../src/main/githubService";

const summaryJson = JSON.stringify({
  data: {
    viewer: {
      login: "octo",
      pullRequests: {
        nodes: [
          {
            number: 7,
            title: "Fix login",
            url: "https://github.com/acme/app/pull/7",
            isDraft: false,
            updatedAt: "2026-11-05T10:00:00Z",
            reviewDecision: "CHANGES_REQUESTED",
            repository: { nameWithOwner: "acme/app" },
            commits: { nodes: [{ commit: { statusCheckRollup: { state: "FAILURE" } } }] },
            reviewThreads: { nodes: [{ isResolved: false }, { isResolved: true }, { isResolved: false }] },
          },
          { number: 8, title: "No checks", url: "https://github.com/acme/app/pull/8", repository: { nameWithOwner: "acme/app" }, commits: { nodes: [{ commit: { statusCheckRollup: null } }] } },
          { number: 9, title: "Not GitHub", url: "https://evil.example/pull/9" },
        ],
      },
    },
    reviewRequests: { nodes: [{ number: 3, title: "Add API", url: "https://github.com/acme/api/pull/3", isDraft: true, repository: { nameWithOwner: "acme/api" }, author: { login: "kim" } }, {}] },
  },
});

/** 마지막 커밋은 10시이다. 그 뒤에 사람이 쓴 글은 리뷰 한 편과 댓글 한 개이다. */
const talk = {
  commits: { nodes: [{ commit: { committedDate: "2026-11-05T10:00:00Z" } }] },
  reviews: { nodes: [
    { author: { __typename: "User", login: "kim" }, body: "<!-- marker -->\n### Review\nKeep the order.", createdAt: "2026-11-05T12:00:00Z" },
    { author: { __typename: "User", login: "kim" }, body: "", createdAt: "2026-11-05T12:00:00Z" },
    { author: { __typename: "User", login: "octo" }, body: "my draft", createdAt: null },
    { author: { __typename: "User", login: "kim" }, body: "answered by the commit", createdAt: "2026-11-05T09:00:00Z" },
  ] },
  comments: { nodes: [
    { author: { __typename: "Bot", login: "ci" }, body: "status", createdAt: "2026-11-05T12:00:00Z" },
    { author: { __typename: "User", login: "octo" }, body: "@codex review", createdAt: "2026-11-05T12:00:00Z" },
    { author: { __typename: "User", login: "lee" }, body: "Rename it.", createdAt: "2026-11-05T11:00:00Z" },
  ] },
};

describe("GitHub summary", () => {
  it("counts the comments that people wrote after the last commit", () => {
    const pull = { number: 7, url: "https://github.com/acme/app/pull/7", reviewThreads: { nodes: [] }, ...talk };
    expect(parseSummary(JSON.stringify({ data: { viewer: { pullRequests: { nodes: [pull] } } } })).myPullRequests[0]!.newComments).toBe(2);
  });

  it("reads my pull requests with checks and unresolved review threads", () => {
    const summary = parseSummary(summaryJson);
    expect(summary.login).toBe("octo");
    expect(summary.myPullRequests.map((pull) => [pull.number, pull.checks, pull.unresolvedThreads])).toEqual([
      [7, "FAILURE", 2],
      [8, null, null],
    ]);
    expect(summary.reviewRequests).toEqual([
      expect.objectContaining({ number: 3, repository: "acme/api", author: "kim", isDraft: true, unresolvedThreads: null }),
    ]);
  });

  it("tells how many of my pull requests were not read, and leaves out archived repositories", () => {
    const pull = (number: number, isArchived = false) => ({ number, url: `https://github.com/acme/app/pull/${number}`, repository: { nameWithOwner: "acme/app", isArchived } });
    const read = (totalCount: number) => parseSummary(JSON.stringify({ data: { viewer: { pullRequests: { totalCount, nodes: [pull(1), pull(2, true)] } } } }));
    expect(read(2).myPullRequests.map(({ number }) => number)).toEqual([1]);
    expect(read(2).morePullRequests).toBeUndefined();
    expect(read(5).morePullRequests).toBe(3);
  });

  it("asks gh for one GraphQL query", async () => {
    const calls: string[][] = [];
    await readGitHubSummary(async (args) => (calls.push(args), summaryJson));
    expect(calls).toHaveLength(1);
    expect(calls[0]!.slice(0, 3)).toEqual(["api", "graphql", "-f"]);
    // 읽지 않은 수와 보관한 저장소는 이 항목으로 안다.
    expect(calls[0]![3]).toMatch(/viewer \{[^}]*?pullRequests\(first: 100, states: OPEN,[^)]*\) \{\s*totalCount\s/);
    expect(calls[0]![3]).toContain("isArchived");
    // 초안은 커밋 앞에 만들고 뒤에 제출할 수 있다.
    expect(calls[0]![3]).toMatch(/reviews\(last: 10\) \{[^}]*\} nodes \{ author \{[^}]*\} body createdAt: submittedAt \}/);
  });
});

describe("hand-off prompt", () => {
  const threadsJson = (threads: unknown[]) =>
    JSON.stringify({ data: { repository: { pullRequest: { url: "https://github.com/acme/app/pull/7", title: "Fix login", reviewThreads: { nodes: threads } } } } });

  it("lists only unresolved threads with file, line and comments", () => {
    const prompt = reviewPrompt(
      threadsJson([
        { isResolved: false, path: "src/a.ts", line: 12, comments: { nodes: [{ author: { login: "kim" }, body: "Handle null here." }, { author: { login: "octo" }, body: "ok" }] } },
        { isResolved: true, path: "src/b.ts", line: 3, comments: { nodes: [{ author: { login: "kim" }, body: "resolved" }] } },
      ]),
    );
    expect(prompt).toContain("PR: https://github.com/acme/app/pull/7 (Fix login)");
    expect(prompt).toContain("1. src/a.ts:12\nkim: Handle null here.\nocto: ok");
    expect(prompt).not.toContain("resolved");
  });

  it("adds the comments that people wrote after the last commit, oldest first", () => {
    const prompt = reviewPrompt(JSON.stringify({ data: { repository: { pullRequest: { url: "https://github.com/acme/app/pull/7", title: "t", ...talk } } } }));
    expect(prompt.split("\n")[0]).toBe("다음 PR 의 해결되지 않은 리뷰 코멘트를 확인하고 반영해 주세요.");
    expect(prompt).toMatch(/\n마지막 커밋 뒤에 온 리뷰와 댓글:\nlee: Rename it\.\n\nkim: ### Review\nKeep the order\.$/);
    expect(prompt).not.toContain("없습니다");
    const more = (first: string) => reviewPrompt(JSON.stringify({ data: { repository: { pullRequest: { url: "https://github.com/acme/app/pull/7", title: "t", ...talk,
      comments: { pageInfo: { hasPreviousPage: true }, nodes: [{ author: { __typename: "Bot" }, body: "status", createdAt: first }] } } } } }));
    expect(more("2026-11-05T11:00:00Z")).toContain("댓글 10개만 읽었습니다");
    expect(more("2026-11-05T09:00:00Z")).not.toContain("댓글 10개만 읽었습니다");
  });

  it("asks to fix failed CI checks, with or without review comments", () => {
    const json = (threads: unknown[], nodes: unknown[]) => JSON.stringify({ data: { repository: { pullRequest: { url: "https://github.com/acme/app/pull/7", title: "t", reviewThreads: { nodes: threads },
      commits: { nodes: [{ commit: { statusCheckRollup: { contexts: { totalCount: nodes.length + 1, nodes } } } }] } } } } });
    const checks = [{ name: "unit", conclusion: "FAILURE", detailsUrl: "https://ci.example/1" }, { name: "lint", conclusion: "SUCCESS" }, { context: "legacy", state: "ERROR", targetUrl: null }, { name: "slow", conclusion: null }];
    const only = reviewPrompt(json([], checks));
    expect(only.split("\n")[0]).toBe("다음 PR 의 실패한 CI 검사의 원인을 찾아 고쳐 주세요.");
    expect(only).toContain("실패한 CI 검사:\n- unit https://ci.example/1\n- legacy\n(검사 5개 중 앞의 4개만");
    expect(only).not.toContain("lint");
    const both = reviewPrompt(json([{ isResolved: false, path: "a.ts", line: 1, comments: { nodes: [{ author: { login: "k" }, body: "fix" }] } }], checks));
    expect(both.split("\n")[0]).toContain("리뷰 코멘트를 확인하고");
    expect(both).toContain("1. a.ts:1\nk: fix");
    // 읽은 쪽의 검사가 모두 성공해도 CI 전체가 실패이면 CI 를 고치라고 한다.
    const hidden = reviewPrompt(json([], [{ name: "lint", conclusion: "SUCCESS" }]).replace('"contexts"', '"state":"FAILURE","contexts"'));
    expect(hidden.split("\n")[0]).toBe("다음 PR 의 실패한 CI 검사의 원인을 찾아 고쳐 주세요.");
    expect(hidden).toContain("(읽은 검사 중에는 없습니다. PR 에서 확인하세요.)\n(검사 2개 중 앞의 1개만");
  });

  it("asks to fix the conflict first, because GitHub starts no check for a PR in conflict", () => {
    const node = { number: 7, url: "https://github.com/acme/app/pull/7", title: "t", mergeable: "CONFLICTING", baseRefName: "dev" };
    const mine = (mergeable: string) => parseSummary(JSON.stringify({ data: { viewer: { pullRequests: { nodes: [{ ...node, mergeable }] } } } })).myPullRequests[0]!.conflict;
    expect([mine("CONFLICTING"), mine("MERGEABLE"), mine("UNKNOWN")]).toEqual([true, false, false]);
    const prompt = reviewPrompt(JSON.stringify({ data: { repository: { pullRequest: node } } }));
    expect(prompt.split("\n")[0]).toBe("다음 PR 의 대상 브랜치 dev 와의 충돌을 고쳐 주세요. origin 에서 새로 가져와 합치세요.");
  });

  it("says when a thread or the PR has more than one page", () => {
    const json = JSON.stringify({
      data: {
        repository: {
          pullRequest: {
            url: "https://github.com/acme/app/pull/7",
            title: "t",
            reviewThreads: {
              totalCount: 130,
              nodes: [{ isResolved: false, path: "a.ts", line: 1, comments: { totalCount: 25, nodes: [{ author: { login: "k" }, body: "first" }] } }],
            },
          },
        },
      },
    });
    const prompt = reviewPrompt(json);
    expect(prompt).toContain("코멘트 25개 중 앞의 1개만");
    expect(prompt).toContain("리뷰 스레드 130개 중 앞의 1개만");
    expect(reviewPrompt(json.replace('"totalCount":25', '"totalCount":1').replace('"totalCount":130', '"totalCount":1'))).not.toContain("만 넣었습니다");
  });

  it("clips very long comments", () => {
    const prompt = reviewPrompt(threadsJson([{ isResolved: false, path: "a", line: 1, comments: { nodes: [{ author: { login: "k" }, body: "x".repeat(5000) }] } }]));
    expect(prompt.length).toBeLessThan(2_300);
    expect(prompt).toContain("…(생략)");
  });

  it("accepts only github.com pull request URLs and passes them as variables", async () => {
    expect(parsePullRequestUrl("https://github.com/acme/app/pull/7")).toEqual({ owner: "acme", name: "app", number: 7 });
    expect(parsePullRequestUrl("https://github.com/mona_acme/app/pull/7")).toEqual({ owner: "mona_acme", name: "app", number: 7 });
    for (const bad of ["https://github.com/acme/app/issues/7", "https://evil.example/acme/app/pull/7", "https://github.com/a/b/pull/7?x=1", 7]) {
      expect(parsePullRequestUrl(bad)).toBeNull();
    }
    await expect(readReviewPrompt("https://evil.example/x", null, async () => "")).rejects.toThrow();
    const calls: string[][] = [];
    await readReviewPrompt("https://github.com/acme/app/pull/7", null, async (args) => (calls.push(args), threadsJson([])));
    expect(calls[0]).toEqual(expect.arrayContaining(["owner=acme", "name=app", "number=7"]));
  });
});

describe("GitHub Project", () => {
  const issue = (number: number, repository: string, state = "OPEN", status: string | null = "Todo") => ({
    fieldValueByName: status ? { name: status } : null,
    content: { __typename: "Issue", number, title: `Issue ${number}`, url: `https://github.com/${repository}/issues/${number}`, state, repository: { nameWithOwner: repository } },
  });
  const page = (nodes: unknown[], endCursor: string | null = null) =>
    JSON.stringify({
      data: {
        repositoryOwner: {
          projectV2: { title: "Akra", url: "https://github.com/users/sample/projects/1", items: { pageInfo: { hasNextPage: endCursor !== null, endCursor }, nodes } },
        },
      },
    });

  it("accepts owner/number and project addresses only", () => {
    expect(parseProjectRef("sample/1")).toEqual({ owner: "sample", number: 1 });
    expect(parseProjectRef(" https://github.com/users/sample/projects/12/views/3 ")).toEqual({ owner: "sample", number: 12 });
    expect(parseProjectRef("https://github.com/orgs/acme-co/projects/4")).toEqual({ owner: "acme-co", number: 4 });
    expect(parseProjectRef("mona_acme/2")).toEqual({ owner: "mona_acme", number: 2 });
    expect(parseProjectRef("https://github.com/users/mona_acme/projects/2")).toEqual({ owner: "mona_acme", number: 2 });
    expect(parseProjectRef("sample/0")).toBeNull();
    expect(parseProjectRef("sample/widgets")).toBeNull();
    expect(parseProjectRef("https://evil.example/users/sample/projects/1")).toBeNull();
    expect(parseProjectRef("https://github.com/sample/widgets/projects/1")).toBeNull();
    expect(parseProjectRef(1)).toBeNull();
  });

  it("keeps open issues, pull requests and drafts, and counts closed items", () => {
    const read = parseProjectPage(
      page([
        issue(1, "sample/widgets"),
        issue(2, "sample/widgets", "CLOSED"),
        { fieldValueByName: { name: "Done" }, content: { __typename: "PullRequest", number: 3, title: "PR", url: "https://github.com/sample/lib/pull/3", state: "MERGED", repository: { nameWithOwner: "sample/lib" } } },
        { fieldValueByName: { name: "In progress" }, content: { __typename: "PullRequest", number: 4, title: "PR", url: "https://github.com/sample/lib/pull/4", state: "OPEN", repository: { nameWithOwner: "sample/lib" } } },
        { fieldValueByName: null, content: { __typename: "DraftIssue", title: "Idea" } },
        { fieldValueByName: null, content: null },
        { content: { __typename: "Issue", number: 5, title: "x", url: "https://evil.example/issues/5", state: "OPEN" } },
      ]),
    );
    expect(read.title).toBe("Akra");
    expect(read.closedCount).toBe(2);
    expect(read.nextCursor).toBeNull();
    expect(read.items).toEqual([
      { kind: "issue", title: "Issue 1", url: "https://github.com/sample/widgets/issues/1", repository: "sample/widgets", number: 1, status: "Todo" },
      { kind: "pullRequest", title: "PR", url: "https://github.com/sample/lib/pull/4", repository: "sample/lib", number: 4, status: "In progress" },
      { kind: "draft", title: "Idea", url: null, repository: null, number: null, status: null },
    ]);
  });

  it("reports a missing project", () => {
    expect(() => parseProjectPage(JSON.stringify({ data: { repositoryOwner: { projectV2: null } } }))).toThrow("Project 를 찾을 수 없습니다");
    expect(() => parseProjectPage(JSON.stringify({ data: { repositoryOwner: null } }))).toThrow("Project 를 찾을 수 없습니다");
  });

  it("follows the cursor and stops at the page limit", async () => {
    const calls: string[][] = [];
    const two = await readProject("sample/1", async (args) => {
      calls.push(args);
      return calls.length === 1 ? page([issue(1, "sample/a")], "c1") : page([issue(2, "sample/b")]);
    });
    expect(two.items.map((item) => item.number)).toEqual([1, 2]);
    expect(two.truncated).toBe(false);
    expect(calls[0]).toEqual(expect.arrayContaining(["owner=sample", "number=1"]));
    expect(calls[0]!.some((arg) => arg.startsWith("cursor="))).toBe(false);
    expect(calls[1]).toEqual(expect.arrayContaining(["cursor=c1"]));

    let count = 0;
    const endless = await readProject("sample/1", async () => page([issue((count += 1), "sample/a")], `c${count}`));
    expect(endless.items).toHaveLength(5);
    expect(endless.truncated).toBe(true);
  });

  it("refuses a bad project before calling gh", async () => {
    let called = false;
    await expect(
      readProject("not a project", async () => {
        called = true;
        return "";
      }),
    ).rejects.toThrow("owner/번호");
    expect(called).toBe(false);
  });
});

describe("why gh failed", () => {
  // 실제 gh 의 글이다.
  it.each([
    ["To get started with GitHub CLI, please run:  gh auth login\nAlternatively, populate the GH_TOKEN environment variable", 4, "GitHub 로그인이 필요합니다. 터미널에서 `gh auth login` 을 실행한 뒤 새로 고치세요."],
    ["HTTP 401: Bad credentials (https://api.github.com/graphql)\nTry authenticating with:  gh auth login -h github.com\n", 1, "GitHub 로그인이 필요합니다. 터미널에서 `gh auth login` 을 실행한 뒤 새로 고치세요."],
    ['Post "https://api.github.com/graphql": proxyconnect tcp: dial tcp 127.0.0.1:9: connectex: refused', 1, 'GitHub 에 연결하지 못했습니다. 인터넷 연결을 확인하세요. Post "https://api.github.com/graphql": proxyconnect tcp: dial tcp 127.0.0.1:9: connectex: refused'],
    ["error connecting to api.github.com\ncheck your internet connection or https://githubstatus.com", 1, "GitHub 에 연결하지 못했습니다. 인터넷 연결을 확인하세요. error connecting to api.github.com\ncheck your internet connection or https://githubstatus.com"],
    ["a pull request for branch \"feat/x\" already exists", 1, "a pull request for branch \"feat/x\" already exists"],
    ["", 2, "gh 가 실패했습니다 (종료 코드 2)."],
  ])("says what to do: %s", (stderr, code, message) => expect(ghFailure(stderr, code, {})).toBe(message));

  it("names the variable of a token that ended, because gh refuses a login then", () => {
    const ended = "HTTP 401: Bad credentials (https://api.github.com/graphql)";
    expect(ghFailure(ended, 1, { GITHUB_TOKEN: "secret" })).toBe("환경 변수 GITHUB_TOKEN 의 GitHub 토큰을 쓸 수 없습니다. 토큰을 바꾸거나 변수를 지운 뒤 앱을 다시 여세요.");
    expect(ghFailure(ended, 1, { GH_TOKEN: "secret", GITHUB_TOKEN: "other" })).toContain("환경 변수 GH_TOKEN 의");
  });

  it("says that gh is missing or has no login", async () => {
    const start = () => {
      const child = Object.assign(new EventEmitter(), { stdin: new PassThrough(), stdout: new PassThrough(), stderr: new PassThrough() });
      spawn.mockReturnValueOnce(child);
      return child;
    };
    const locked = start(), refused = expect(runGh(["api", "user"])).rejects.toThrow("GitHub 로그인이 필요합니다.");
    locked.emit("close", 4);
    await refused;
    const child = start();
    const read = expect(runGh(["api", "user"])).rejects.toThrow("GitHub CLI(gh)가 없습니다. https://cli.github.com 에서 설치한 뒤 앱을 다시 여세요.");
    child.emit("error", Object.assign(new Error("spawn gh ENOENT"), { code: "ENOENT" }));
    await read;
  });
});

describe("gh time limit", () => {
  it("reports a stopped gh as a timeout and gives a write request more time", async () => {
    vi.useFakeTimers();
    try {
      const start = () => {
        const child = Object.assign(new EventEmitter(), { stdin: new PassThrough(), stdout: new PassThrough(), stderr: new PassThrough(),
          kill: vi.fn(() => child.emit("close", null)) });
        spawn.mockReturnValueOnce(child);
        return child;
      };
      start();
      const read = expect(runGh(["api", "user"])).rejects.toBeInstanceOf(GhTimeoutError);
      vi.advanceTimersByTime(20_000);
      await read;

      const child = start();
      const write = expect(runGhWrite(["pr", "create"])).rejects.toBeInstanceOf(GhTimeoutError);
      vi.advanceTimersByTime(119_000);
      expect(child.kill).not.toHaveBeenCalled();
      vi.advanceTimersByTime(1_000);
      await write;
    } finally {
      vi.useRealTimers();
    }
  });
});
