// 스레드 cwd 의 브랜치가 기준 브랜치 뒤에 더한 커밋과 그 브랜치의 PR 을 읽는다 (R10). 모두 읽기 명령이다.
// 에이전트가 커밋까지 하면 작업 트리 목록은 비어 보인다. 그때 무엇을 커밋했고 push 와 PR 이 어디까지 됐는지 보여 준다.
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import type { GitBranchSummary, GitChecksState, GitCommit, GitCommitDiff, GitPullRequest, RemoteAhead } from "../shared/bridge";
import { t } from "../shared/i18n";
import { branchFolder, failureMessage, type GitReadOptions, LOCAL_GIT_READ, NOT_A_REPOSITORY, requireDirectory, runGit } from "./gitStatus";
import { type GhRunner, runGh } from "./githubService";

/** 한 번에 보여 주는 커밋 수이다. 더 많으면 최근 것만 보여 준다. */
const COMMIT_LIMIT = 100;
const LOG_OUTPUT_LIMIT = 1 << 20;
/** 커밋 하나의 diff 한도이다. 넘으면 앞부분만 보여 준다. */
const COMMIT_DIFF_LIMIT = 2 << 20;
/** `-z` 와 함께 쓴다. 필드와 커밋이 모두 NUL 로 끝난다. 제목과 이름에는 NUL 이 들어갈 수 없다. */
const LOG_FIELDS = 5;
const LOG_FORMAT = "--format=%H%x00%h%x00%ct%x00%an%x00%s";
/** GitHub 가 새 PR 의 본문에 넣는 양식의 자리이다. 앞의 것을 먼저 쓴다.
 * shortcut: 대소문자를 섞은 이름, 양식이 여럿인 폴더, 조직의 `.github` 저장소는 보지 않는다. 필요하면 트리를 읽어서 고른다. */
const PR_TEMPLATES = [".github/", "", "docs/"].flatMap((folder) => ["pull_request_template.md", "PULL_REQUEST_TEMPLATE.md"].map((name) => folder + name));
/** 바이트이다. PR 을 만들 때 본문은 60,000자까지이다. 더 긴 글은 넣지 않는다. */
const PR_BODY_LIMIT = 60_000;
/** 같은 브랜치의 PR 을 다시 묻지 않는 시간이다. 파일을 스테이지할 때마다 gh 를 부르지 않게 한다. */
const PULL_REQUEST_CACHE_MS = 60_000;
/** push 한 뒤 이만큼 지나도 검사가 하나도 없고 병합할 수 있으면, 검사를 돌리지 않는 저장소이다. */
const CHECKS_START_MS = 120_000;
const PULL_REQUEST_FIELDS = "number,title,url,state,isDraft,baseRefName,headRefOid,statusCheckRollup,isCrossRepository,mergeable,mergeStateStatus,updatedAt";

/** `origin` 주소에서 GitHub 의 `owner/name` 을 읽는다. GitHub 가 아니면 null 이다. */
export function parseGitHubRemote(url: string): string | null {
  const match = /^(?:https:\/\/(?:[^@/\s]+@)?github\.com\/|git@github\.com:|ssh:\/\/git@github\.com\/)([\w.-]+)\/([\w.-]+?)(?:\.git)?\/?$/.exec(url.trim());
  return match ? `${match[1]}/${match[2]}` : null;
}

/** 폴더의 `origin` 이 가리키는 GitHub `owner/name` 이다 (R11). git 저장소가 아니거나 GitHub 가 아니면 null 이다. */
export async function readGitHubRepository(cwdInput: unknown): Promise<string | null> {
  const output = await runGit(await requireDirectory(cwdInput), ["remote", "get-url", "origin"], 4096);
  return output.code === 0 ? parseGitHubRemote(output.stdout) : null;
}

/** `git log -z` 출력(위 형식)을 커밋 목록으로 바꾼다. push 여부는 부르는 쪽이 채운다. */
export function parseCommitLog(output: string): Omit<GitCommit, "pushed">[] {
  const fields = output.split("\0");
  const commits: Omit<GitCommit, "pushed">[] = [];
  for (let index = 0; index + LOG_FIELDS <= fields.length; index += LOG_FIELDS) {
    const [sha, shortSha, time, author, subject] = fields.slice(index, index + LOG_FIELDS) as [string, string, string, string, string];
    commits.push({ sha, shortSha, committedAt: Number(time), author, subject });
  }
  return commits;
}

const FAILED_CHECKS = new Set(["FAILURE", "ERROR", "TIMED_OUT", "CANCELLED", "ACTION_REQUIRED", "STARTUP_FAILURE"]);

/** `gh` 의 `statusCheckRollup` 목록을 상태 하나로 줄인다. 실패가 하나라도 있으면 실패, 끝나지 않은 것이 있으면 진행 중이다. */
export function checksRollup(items: unknown): GitChecksState | null {
  if (!Array.isArray(items) || items.length === 0) return null;
  let pending = false;
  for (const item of items as Array<{ status?: unknown; conclusion?: unknown; state?: unknown }>) {
    // 검사 실행은 status 와 conclusion 을, 커밋 상태는 state 를 준다.
    const result = String(item.conclusion || item.state || "").toUpperCase();
    if (FAILED_CHECKS.has(result)) return "FAILURE";
    const finished = item.state !== undefined ? result !== "PENDING" && result !== "EXPECTED" : String(item.status).toUpperCase() === "COMPLETED";
    if (!finished) pending = true;
  }
  return pending ? "PENDING" : "SUCCESS";
}

/** gh 의 PR 목록에서 이 저장소의 브랜치로 올린 가장 최근 PR 을 고른다. fork 에서 올린 같은 이름의 브랜치는 뺀다. */
export function parsePullRequest(output: string): GitPullRequest | null {
  const raw = (JSON.parse(output) as Array<Record<string, unknown>>).find((item) => item.isCrossRepository !== true);
  if (!raw || typeof raw.number !== "number" || typeof raw.url !== "string") return null;
  const state = raw.state === "MERGED" || raw.state === "CLOSED" ? raw.state : "OPEN";
  return {
    number: raw.number,
    title: String(raw.title ?? ""),
    url: raw.url,
    state,
    isDraft: raw.isDraft === true,
    baseBranch: String(raw.baseRefName ?? ""),
    ...(typeof raw.headRefOid === "string" && /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/.test(raw.headRefOid) ? { headOid: raw.headRefOid } : {}),
    checks: checksRollup(raw.statusCheckRollup),
    ...(raw.mergeStateStatus === "CLEAN" && checksRollup(raw.statusCheckRollup) === null && Date.now() - Date.parse(String(raw.updatedAt)) > CHECKS_START_MS ? { withoutChecks: true } : {}),
    ...(raw.mergeable === "CONFLICTING" ? { conflict: true } : {}),
  };
}

const OPEN_COMMENTS_QUERY = `query($owner: String!, $name: String!, $branch: String!) {
  repository(owner: $owner, name: $name) {
    pullRequests(headRefName: $branch, states: OPEN, last: 5) { nodes { number reviewThreads(last: 100) { nodes { isResolved } } } }
  }
}`;

/** 브랜치의 열린 PR 마다 해결하지 않은 의견의 수이다. `gh pr list` 는 이것을 주지 않는다. 읽지 못해도 PR 은 보인다. */
async function readOpenComments(repository: string, branch: string, run: GhRunner): Promise<ReadonlyMap<number, number>> {
  const [owner, name] = repository.split("/");
  try {
    const answer = JSON.parse(await run(["api", "graphql", "-f", `query=${OPEN_COMMENTS_QUERY}`, "-f", `owner=${owner}`, "-f", `name=${name}`, "-f", `branch=${branch}`])) as {
      data: { repository: { pullRequests: { nodes: Array<{ number: number; reviewThreads: { nodes: Array<{ isResolved: boolean }> } }> } } };
    };
    return new Map(answer.data.repository.pullRequests.nodes.map((pull) => [pull.number, pull.reviewThreads.nodes.filter((thread) => !thread.isResolved).length]));
  } catch {
    return new Map();
  }
}

const pullRequestCache = new Map<string, { at: number; read: number; pullRequest: GitPullRequest | null }>();
/** 읽기를 시작한 차례이다. 먼저 시작해서 늦게 끝난 답과, 저장한 것을 지우기 전에 시작한 답은 저장하지 않는다. */
let pullRequestReads = 0;
let clearedReads = 0;
const pullRequestKey = (repository: string, branch: string): string => `${repository}\n${branch}`;

/** 저장한 PR 을 지운다. PR 을 만들거나 바꾼 뒤에 부른다. */
export function clearPullRequestCache(): void {
  clearedReads = pullRequestReads;
  pullRequestCache.clear();
}

/**
 * 브랜치의 PR 을 gh 로 읽는다. gh 는 저장소 밖에서 실행한다 (`runGh`). 그래서 저장소를 `--repo` 로 준다.
 * 성공한 결과만 잠깐 저장한다. `fresh` 이면 저장한 값을 쓰지 않는다.
 */
async function readPullRequest(repository: string, branch: string, fresh: boolean, run: GhRunner): Promise<GitPullRequest | null> {
  const key = pullRequestKey(repository, branch);
  const cached = pullRequestCache.get(key);
  if (!fresh && cached && Date.now() - cached.at < PULL_REQUEST_CACHE_MS) {
    return cached.pullRequest;
  }
  const read = ++pullRequestReads;
  // 나란히 물어서 PR 이 늦게 보이지 않게 한다.
  const [listed, comments] = await Promise.all([
    run(["pr", "list", "--repo", repository, `--head=${branch}`, "--state", "all", "--limit", "5", "--json", PULL_REQUEST_FIELDS]),
    readOpenComments(repository, branch, run),
  ]);
  const found = parsePullRequest(listed), openComments = found?.state === "OPEN" ? comments.get(found.number) : 0;
  const pullRequest = found && openComments ? { ...found, openComments } : found;
  if (read > Math.max(clearedReads, pullRequestCache.get(key)?.read ?? 0)) pullRequestCache.set(key, { at: Date.now(), read, pullRequest });
  return pullRequest;
}

const usualBases = new Map<string, string | null>();

/** 저장소의 최근 PR 이 가장 많이 쓴 대상 브랜치이다. 저장소의 습관이므로 앱이 켜져 있는 동안 한 번만 묻는다. 모르면 null 이다. */
export async function readUsualBase(repository: string, run: GhRunner): Promise<string | null> {
  const known = usualBases.get(repository);
  if (known !== undefined) return known;
  const recent = JSON.parse(await run(["pr", "list", "--repo", repository, "--state", "all", "--limit", "10", "--json", "baseRefName"])) as Array<{ baseRefName: string }>;
  const counts = new Map<string, number>();
  for (const { baseRefName } of recent) counts.set(baseRefName, (counts.get(baseRefName) ?? 0) + 1);
  const usual = [...counts].sort((left, right) => right[1] - left[1])[0]?.[0] ?? null;
  usualBases.set(repository, usual);
  return usual;
}

type GitLine = (...args: string[]) => Promise<string | null>;

/** `origin/<이름>` 이 push 할 곳의 같은 이름 브랜치인지 본다. push 주소가 다르거나 이름을 바꿔 가져오는 저장소에서는 아니다. */
export async function tracksPushTarget(git: GitLine): Promise<boolean> {
  const url = await git("remote", "get-url", "origin");
  if (url === null || url !== (await git("remote", "get-url", "--push", "--all", "origin"))) return false;
  const branches = ((await git("config", "--get-all", "remote.origin.fetch")) ?? "").split(/\r?\n/).filter((refspec) => /^\+?refs\/heads\//.test(refspec));
  return branches.length > 0 && branches.every((refspec) => /^\+?refs\/heads\/([^:]+):refs\/remotes\/origin\/\1$/.test(refspec));
}

/** 이보다 오래된 브랜치 기록은 보지 않는다. 명령행의 길이에도 한도가 있다. */
const REFLOG_LIMIT = 200;

/** 원격 브랜치에만 있는 커밋을 센다. 이 브랜치의 기록에 있던 커밋은 사용자가 다시 쓴 것이다. 합치면 버린 커밋이 돌아온다. */
async function readRemoteAhead(branch: string, head: string, git: GitLine): Promise<RemoteAhead | null> {
  const tip = await git("rev-parse", `refs/remotes/origin/${branch}`);
  if (!tip) return null;
  const count = async (...known: string[]) => Number(await git("rev-list", "--count", tip, "--not", ...known));
  const missing = await count(head);
  if (!missing) return null;
  const reflog = await git("reflog", "show", "-n", String(REFLOG_LIMIT), "--format=%H", `refs/heads/${branch}`, "--");
  const fresh = await count(head, ...new Set((reflog ?? "").split(/\r?\n/).filter(Boolean)));
  return { kind: "commits", tip, count: missing, dropped: missing - fresh };
}

/** 폴더마다 마지막으로 합쳐 본 두 커밋과 그 결과이다. 커밋이 같으면 결과도 같다. */
const mergeTries = new Map<string, { key: string; conflicts?: string[] }>();

/** 기준 브랜치가 앞선 만큼과 합치면 충돌할 파일을 읽는다. 합친 결과는 임시 폴더에 쓰고 지우므로 저장소는 바뀌지 않는다. */
async function readBehind(cwd: string, base: string, head: string, count: number, git: GitLine): Promise<{ count: number; conflicts?: string[] } | null> {
  if (!count) return null;
  // 저장소가 정한 병합 프로그램은 읽는 화면에서 실행하지 않는다.
  if ((await git("config", "--get-regexp", "^merge\\..*\\.driver$")) !== null) return { count };
  const key = `${head} ${await git("rev-parse", base)}`, known = mergeTries.get(cwd);
  if (known?.key === key) return { count, ...(known.conflicts ? { conflicts: known.conflicts } : {}) };
  const objects = await git("rev-parse", "--path-format=absolute", "--git-path", "objects");
  const scratch = await mkdtemp(join(tmpdir(), "akra-merge-")).catch(() => null);
  if (!objects || !scratch) return { count };
  const merged = await runGit(cwd, ["-c", "merge.renormalize=false", "merge-tree", "--write-tree", "--no-messages", "--name-only", "-z", ...key.split(" ")], LOG_OUTPUT_LIMIT,
    { env: { GIT_OBJECT_DIRECTORY: scratch, GIT_ALTERNATE_OBJECT_DIRECTORIES: objects } }).finally(() => rm(scratch, { recursive: true, force: true }).catch(() => {}));
  // 0 은 깨끗한 병합, 1 은 충돌이다. 다른 값은 이 명령이 없는 git (2.38 전) 이나 실패이므로 기억하지 않는다. 첫 칸은 tree 의 id 이다.
  if ((merged.code !== 0 && merged.code !== 1) || merged.truncated || merged.timedOut) return { count };
  const found = merged.code === 1 ? { conflicts: merged.stdout.split("\0").slice(1).filter(Boolean) } : {};
  mergeTries.set(cwd, { key, ...found });
  return { count, ...found };
}

/** 새 PR 의 본문으로 쓸 글이다: 대상 브랜치의 양식, 없으면 하나뿐인 커밋의 본문. 둘 다 없으면 빈 글이다. */
async function newPullRequestBody(cwd: string, base: string, commits: GitCommit[], options?: GitReadOptions): Promise<string> {
  const found = await runGit(cwd, ["cat-file", "--batch"], PR_BODY_LIMIT, { ...options, stdin: PR_TEMPLATES.map((path) => `${base}:${path}\n`).join("") });
  // 없는 자리는 `… missing` 한 줄이다. 처음 나오는 머리글이 먼저 쓸 양식이다.
  const head = /^[0-9a-f]{40,64} blob (\d+)\n/m.exec(found.stdout);
  if (head) {
    const text = Buffer.from(found.stdout.slice(head.index + head[0].length)), size = Number(head[1]);
    if (text.length >= size) return text.subarray(0, size).toString().replace(/\r\n/g, "\n").trim();
  }
  if (commits.length !== 1) return "";
  const body = await runGit(cwd, ["show", "-s", "--format=%b", "--end-of-options", commits[0]!.sha], PR_BODY_LIMIT, options);
  return body.code === 0 && !body.truncated ? body.stdout.replace(/^(?:co-authored-by|signed-off-by): .*$/gim, "").trim() : "";
}

/**
 * 브랜치의 커밋과 PR 을 읽는다. 기준 브랜치는 처음 찾은 것이다:
 * PR 의 대상 브랜치, 이 브랜치를 만든 원격 브랜치(upstream 이나 reflog 의 첫 줄), 이 저장소의 PR 이 많이 쓰는 대상,
 * `origin/HEAD`, `origin/main`, `origin/master`.
 * shortcut: 만든 곳을 모르고 gh 도 없으면 `origin/HEAD` 와 비교한다. 다른 브랜치에서 갈라졌으면 커밋이 많이 나온다.
 * 화면이 기준을 보여 준다. 필요하면 폴더별 기준 브랜치 설정을 더한다.
 */
export async function readBranchSummary(cwdInput: unknown, fresh: unknown = false, run: GhRunner = runGh, localOnly = false): Promise<GitBranchSummary> {
  const cwd = await requireDirectory(cwdInput);
  const options = localOnly ? LOCAL_GIT_READ : undefined;
  /** 성공하면 출력을, 실패하면 null 을 준다. */
  const git = async (...args: string[]): Promise<string | null> => {
    const output = await runGit(cwd, args, 1 << 14, options);
    return output.code === 0 ? output.stdout.trim() : null;
  };
  /** 커밋을 가리키는 ref 이면 그 이름을, 아니면 null 을 준다. */
  const existing = async (ref: string | null): Promise<string | null> =>
    ref && (await git("rev-parse", "--verify", "-q", "--end-of-options", `${ref}^{commit}`)) !== null ? ref : null;

  const top = await runGit(cwd, ["rev-parse", "--show-toplevel"], 1 << 14, options);
  const root = top.code === 0 ? top.stdout.trim() : null;
  if (root === null) {
    return { ok: false, message: failureMessage(top, NOT_A_REPOSITORY) };
  }
  const branch = await git("symbolic-ref", "-q", "--short", "HEAD");
  const headOid = await git("rev-parse", "--verify", "-q", "HEAD^{commit}");
  // 이 브랜치를 push 한 원격 브랜치이다. upstream 은 쓰지 않는다. `git worktree add -b x <path> origin/main` 으로 만든
  // 브랜치의 upstream 은 `origin/main` 이다.
  const remoteBranch = branch ? await existing(`refs/remotes/origin/${branch}`) : null;
  const unpushedRead = remoteBranch && headOid
    ? runGit(cwd, ["rev-list", "-n", String(COMMIT_LIMIT + 1), "--end-of-options", `${remoteBranch}..${headOid}`], LOG_OUTPUT_LIMIT, options)
    : Promise.resolve(null);
  const upstream = await git("rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}");
  const repository = parseGitHubRemote((await git("remote", "get-url", "origin")) ?? "");

  // gh 는 느릴 수 있다. PR 과 관계없는 git 읽기와 함께 실행한다.
  const pullRequestRead =
    !localOnly && repository && branch
      ? readPullRequest(repository, branch, fresh === true, run).then(
          (pullRequest) => ({ pullRequest, error: null }),
          // 마지막으로 읽은 PR 을 쓴다. 기준 브랜치와 커밋 목록이 그 PR 을 따른다. 화면은 오래된 상태라고 말한다.
          (error: unknown) => ({ pullRequest: pullRequestCache.get(pullRequestKey(repository, branch))?.pullRequest ?? null, error: error instanceof Error ? error.message : String(error) }),
        )
      : Promise.resolve({ pullRequest: null, error: null });
  // push 하면 upstream 은 자기 원격 브랜치가 된다. 만든 곳은 reflog 에 남는다.
  const reflog = branch ? await runGit(cwd, ["reflog", "show", "--format=%gs", `refs/heads/${branch}`, "--"], LOG_OUTPUT_LIMIT, options) : null;
  const created = reflog?.code === 0 && !reflog.truncated
    ? /^branch: Created from (?:refs\/remotes\/)?(origin\/.+)$/.exec(reflog.stdout.trimEnd().split(/\r?\n/).at(-1)!)?.[1] : null;
  let createdFrom: string | null = null;
  for (const name of [upstream, created]) {
    // 만든 브랜치가 지워졌으면 모르는 것과 같다.
    if (name?.startsWith("origin/") && name !== `origin/${branch}`) createdFrom ??= await existing(name);
  }
  const fallbacks = [await git("symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD"), "origin/main", "origin/master"];
  const { pullRequest, error: pullRequestError } = await pullRequestRead;

  const unfetched = pullRequest?.state === "OPEN" && pullRequest.headOid !== undefined && !(await existing(pullRequest.headOid));
  const pushesElsewhere = !(await tracksPushTarget(git));
  const remoteAhead: RemoteAhead | null = pushesElsewhere ? null : unfetched ? { kind: "unfetched" } : branch && remoteBranch && headOid ? await readRemoteAhead(branch, headOid, git) : null;

  const usual = !localOnly && repository && branch && pullRequest?.state !== "OPEN" && !pullRequestError
    ? await readUsualBase(repository, run).catch(() => null) : null;
  // PR 이 열린 브랜치는 보내는 쪽이다 (`dev` 를 `main` 으로 올리는 PR). PR 을 쓴 적이 없는 저장소에서는 바로 push 하는 것이 보통이다.
  const landing = usual !== null && (usual === branch || fallbacks[0] === `origin/${branch}`);

  // 원본 폴더만 돌아간다. 격리 공간이 기준 브랜치를 쓰면 원본 폴더가 그 브랜치로 갈 수 없다.
  const left = usual !== null && usual !== branch && pullRequest?.state === "MERGED" && pullRequest.headOid === headOid;
  const folders = left ? (await git("rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir"))?.split(/\r?\n/) : undefined;
  const returnTo = left && folders?.[0] === folders?.[1] && (await existing(`refs/remotes/origin/${usual}`)) && (await branchFolder(cwd, usual)) === null ? { name: usual, root } : null;

  let base: string | null = null;
  for (const candidate of [pullRequest?.baseBranch ? `origin/${pullRequest.baseBranch}` : null, createdFrom,
    // `dev` 를 `main` 으로 올리는 PR 처럼, 자기 자신은 대상이 아니다.
    usual && usual !== branch ? `origin/${usual}` : null, ...fallbacks]) {
    base = await existing(candidate);
    if (base) break;
  }
  const unpushedResult = await unpushedRead;
  const unpushed = unpushedResult?.code === 0 && !unpushedResult.timedOut && !unpushedResult.truncated
    ? new Set(unpushedResult.stdout.split(/\r?\n/).filter(Boolean)) : null;
  const remoteHasUnpushed = unpushed === null ? null : unpushed.size > 0;
  const shared = { ok: true as const, root, branch, remoteBranch: remoteBranch ? `origin/${branch}` : null,
    ...(landing ? { landing } : {}), ...(returnTo ? { returnTo } : {}), ...(headOid ? { headOid } : {}), ...(remoteAhead ? { remoteAhead } : {}), ...(remoteBranch && pushesElsewhere ? { pushesElsewhere } : {}), repository, pullRequest, pullRequestError };
  if (!base || !headOid) {
    return { ...shared, base, hasUnpushedCommits: remoteHasUnpushed, commits: [], truncated: false };
  }

  const log = await runGit(cwd, ["log", "-z", LOG_FORMAT, "-n", String(COMMIT_LIMIT + 1), "--end-of-options", `${base}..${headOid}`], LOG_OUTPUT_LIMIT, options);
  if (log.code !== 0) {
    return { ok: false, message: failureMessage(log, t("main.gitLogFailed")) };
  }
  const parsed = parseCommitLog(log.stdout);
  // 원격 브랜치가 없으면 push 전이다. 다만 머지한 뒤 지운 브랜치와 브랜치 없이 보는 커밋은 알 수 없다.
  const mergedHead = pullRequest?.state === "MERGED" && (!pullRequest.headOid || pullRequest.headOid === headOid);
  const unknown = remoteBranch ? unpushed === null : branch === null || mergedHead;
  const hasUnpushedCommits = remoteBranch ? remoteHasUnpushed : unknown || parsed.length === 0 ? null : true;
  const commits = parsed.slice(0, COMMIT_LIMIT).map((commit) => ({ ...commit, pushed: unknown ? null : unpushed ? !unpushed.has(commit.sha) : false }));
  const newBody = !localOnly && repository && commits.length > 0 && pullRequest?.state !== "OPEN" ? await newPullRequestBody(cwd, base, commits, options) : "";
  const counts = /^(\d+)\t(\d+)$/.exec((await git("rev-list", "--left-right", "--count", "--end-of-options", `${base}...${headOid}`)) ?? "");
  // 목록은 잘릴 수 있으므로 push 하지 않은 수는 따로 센다. 모르면 null 이다.
  const outside = unknown ? null : remoteBranch ? await git("rev-list", "--count", "--end-of-options", headOid, `^${base}`, `^${remoteBranch}`) : counts?.[2] ?? null;
  const distance = counts && { behind: Number(counts[1]), ahead: Number(counts[2]), unpushed: outside === null ? null : Number(outside) };
  const behind = localOnly || landing || mergedHead || commits.length === 0 ? null : await readBehind(cwd, base, headOid, distance?.behind ?? 0, git);
  return { ...shared, base, ...(distance ? { distance } : {}), ...(behind ? { behind } : {}), commits, hasUnpushedCommits, truncated: parsed.length > COMMIT_LIMIT || log.truncated, ...(newBody ? { newPullRequestBody: newBody } : {}) };
}

/** 커밋 하나의 변경이다 (git diff 형식). 병합 커밋은 첫 부모와 비교한다. */
export async function readCommitDiff(cwdInput: unknown, sha: unknown): Promise<GitCommitDiff> {
  const cwd = await requireDirectory(cwdInput);
  if (typeof sha !== "string" || !/^[0-9a-f]{7,40}$/.test(sha)) {
    throw new Error(t("main.commitIdInvalid"));
  }
  const output = await runGit(cwd, ["show", "--format=", "--first-parent", "--no-color", "--no-ext-diff", "--no-textconv", "--end-of-options", `${sha}^{commit}`, "--"], COMMIT_DIFF_LIMIT);
  if (output.code !== 0) {
    if (/unknown revision|bad revision|bad object/.test(output.stderr)) throw new Error(t("main.commitNotHere"));
    throw new Error(failureMessage(output, t("main.gitShowFailed")));
  }
  return { text: output.stdout, truncated: output.truncated };
}
