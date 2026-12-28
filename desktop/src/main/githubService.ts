// GitHub 업무 패널의 데이터이다 (R4). 공식 CLI `gh` 로 GraphQL 을 호출한다. 자격 증명은 gh 가 OS 키체인에 둔다.
// 앱은 토큰을 읽거나 저장하지 않는다 (D-14). PR 만들기(`runGhWrite`)를 빼면 모두 읽기 요청이다.
import { spawn } from "node:child_process";
import { homedir } from "node:os";

import type { GitHubProject, GitHubProjectItem, GitHubPullRequest, GitHubSummary, PullRequestHandoff } from "../shared/bridge";
import { GH_LOGIN } from "../shared/githubHandoff";
import { t } from "../shared/i18n";
import { branchFolder } from "./gitStatus";

const GH_TIMEOUT_MS = 20_000;
/** 저장소 밖에 쓰는 요청의 한도이다. 보낸 뒤에 끊으면 결과를 알 수 없으므로 읽기보다 오래 기다린다. push 와 같다. */
const GH_WRITE_TIMEOUT_MS = 120_000;
const OUTPUT_LIMIT = 8 << 20;
const MAX_COMMENT_CHARS = 2_000;
/** 리뷰 한 편의 한도이다. 스레드의 코멘트보다 길다. */
export const REVIEW_CHARS = 6_000;
const MAX_PROMPT_CHARS = 20_000;
const MAX_CHECK_NAME_CHARS = 240;
/** Project 항목을 한 번에 읽는 수이다 (GraphQL 의 상한). */
const PROJECT_PAGE_SIZE = 100;
/** Project 항목을 읽는 최대 페이지 수이다. 넘으면 뒤의 항목은 읽지 않는다. */
const MAX_PROJECT_PAGES = 5;

/** `stdin` 을 주면 gh 의 표준 입력에 쓴다 (`--body-file -` 처럼 긴 값을 인자 대신 넘길 때). */
export type GhRunner = (args: string[], stdin?: string) => Promise<string>;

/** gh 를 셸 없이 실행한다. 저장소 폴더 밖(홈)에서 실행해서 git 을 부르지 않게 하고, 대화형 질문을 끈다. */
export const runGh: GhRunner = (args, stdin) => collectGh(args, stdin);

/** GitHub 에 쓰는 요청이다. */
export const runGhWrite: GhRunner = (args, stdin) => collectGh(args, stdin, 0, GH_WRITE_TIMEOUT_MS);

/** Keep the end of a log without storing all of its earlier output. The failed step can be far from the end. */
export const runGhTail: GhRunner = (args) => collectGh(args, undefined, 4 << 20);

/** 한도 안에 끝나지 않아 gh 를 끊었다. 쓰는 요청이면 GitHub 이 이미 처리했을 수 있다. */
export class GhTimeoutError extends Error {}

/** 사람이 할 일이 분명한 오류만 우리말로 바꾼다. 나머지는 gh 의 글이 가장 정확하다. */
export function ghFailure(stderr: string, code: number | null, env: NodeJS.ProcessEnv): string {
  const text = stderr.trim();
  const ended = /\bHTTP 401\b/.test(text);
  // gh 는 저장한 로그인보다 환경 변수의 토큰을 먼저 쓰고, 그때에는 `gh auth login` 도 거절한다.
  const variable = env.GH_TOKEN ? "GH_TOKEN" : env.GITHUB_TOKEN ? "GITHUB_TOKEN" : null;
  if (ended && variable) return `환경 변수 ${variable} 의 GitHub 토큰을 쓸 수 없습니다. 토큰을 바꾸거나 변수를 지운 뒤 앱을 다시 여세요.`;
  // 종료 코드 4 는 로그인한 계정이 없는 것이고, 401 은 끝난 로그인이다.
  if (code === 4 || ended) return `GitHub 로그인이 필요합니다. 터미널에서 \`${GH_LOGIN}\` 을 실행한 뒤 새로 고치세요.`;
  if (/^error connecting to |\bdial tcp\b|\bi\/o timeout\b|\bTLS handshake\b/m.test(text)) return `GitHub 에 연결하지 못했습니다. 인터넷 연결을 확인하세요. ${text}`;
  return text || `gh 가 실패했습니다 (종료 코드 ${code}).`;
}

function collectGh(args: string[], stdin?: string, tailBytes = 0, timeoutMs = GH_TIMEOUT_MS): Promise<string> {
  return new Promise((resolve, reject) => {
    const child = spawn("gh", args, {
      cwd: homedir(),
      windowsHide: true,
      env: { ...process.env, GH_PROMPT_DISABLED: "1", GH_NO_UPDATE_NOTIFIER: "1", NO_COLOR: "1" },
    });
    const chunks: Buffer[] = [];
    let size = 0;
    let stderr = "";
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      child.kill();
    }, timeoutMs);
    child.stdout.on("data", (chunk: Buffer) => {
      size += chunk.length;
      if (tailBytes > 0) {
        chunks.push(chunk);
        while (chunks.length > 1 && size - chunks[0]!.length >= tailBytes) {
          size -= chunks.shift()!.length;
        }
      } else if (size <= OUTPUT_LIMIT) chunks.push(chunk);
    });
    child.stderr.on("data", (chunk: Buffer) => {
      stderr = (stderr + chunk.toString("utf8")).slice(-2000);
    });
    child.on("error", (error: NodeJS.ErrnoException) => {
      clearTimeout(timer);
      reject(new Error(error.code === "ENOENT" ? "GitHub CLI(gh)가 없습니다. https://cli.github.com 에서 설치한 뒤 앱을 다시 여세요." : `gh 를 실행할 수 없습니다: ${error.message}`));
    });
    child.on("close", (code) => {
      clearTimeout(timer);
      if (code === 0) {
        const output = Buffer.concat(chunks);
        resolve((tailBytes ? output.subarray(-tailBytes) : output).toString("utf8"));
      }
      else if (timedOut) reject(new GhTimeoutError(`gh 가 ${timeoutMs / 1000}초 안에 끝나지 않았습니다.`));
      else reject(new Error(ghFailure(stderr, code, process.env)));
    });
    // gh 가 입력을 다 읽기 전에 끝날 수 있다. 실패는 종료 코드가 알린다.
    child.stdin.on("error", () => undefined);
    child.stdin.end(stdin);
  });
}

const COMMENT_FIELDS = "pageInfo { hasPreviousPage } nodes { author { __typename login } body createdAt }";
/** 리뷰의 `createdAt` 은 초안을 만든 때이다. 남이 볼 수 있게 된 때를 쓴다. 제출하지 않은 리뷰는 null 이다. */
const REVIEW_FIELDS = COMMENT_FIELDS.replace("createdAt", "createdAt: submittedAt");

const SUMMARY_QUERY = `query {
  viewer {
    login
    pullRequests(first: 100, states: OPEN, orderBy: {field: UPDATED_AT, direction: DESC}) {
      totalCount
      nodes {
        number title url isDraft updatedAt reviewDecision mergeable
        repository { nameWithOwner isArchived }
        commits(last: 1) { nodes { commit { committedDate statusCheckRollup { state } } } }
        reviewThreads(first: 100) { nodes { isResolved } }
        reviews(last: 10) { ${REVIEW_FIELDS} }
        comments(last: 10) { ${COMMENT_FIELDS} }
      }
    }
  }
  reviewRequests: search(query: "is:open is:pr review-requested:@me archived:false", type: ISSUE, first: 30) {
    nodes {
      ... on PullRequest { number title url isDraft updatedAt repository { nameWithOwner } author { login } }
    }
  }
}`;

const THREADS_QUERY = `query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      url title mergeable baseRefName headRefName isCrossRepository
      reviews(last: 10) { ${REVIEW_FIELDS} }
      comments(last: 10) { ${COMMENT_FIELDS} }
      commits(last: 1) { nodes { commit { committedDate statusCheckRollup { state contexts(first: 100) {
        totalCount
        nodes { ... on CheckRun { name conclusion detailsUrl } ... on StatusContext { context state targetUrl } }
      } } } } }
      reviewThreads(first: 100) {
        totalCount
        nodes { isResolved path line comments(first: 20) { totalCount nodes { author { login } body } } }
      }
    }
  }
}`;

/** GitHub 의 리뷰나 댓글이다. */
export interface RawComment {
  readonly author?: { readonly __typename?: string; readonly login?: string } | null;
  readonly body?: string;
  readonly url?: string;
  readonly createdAt?: string | null;
}

/** 봇이 글의 앞과 뒤에 숨긴 주석을 뗀다. 가운데의 주석은 리뷰가 인용한 코드일 수 있으므로 그대로 둔다. */
export function withoutMarkers(body: string): string {
  let text = body.trim();
  while (text.startsWith("<!--") && text.includes("-->")) text = text.slice(text.indexOf("-->") + 3).trimStart();
  while (text.endsWith("-->") && text.includes("<!--")) text = text.slice(0, text.lastIndexOf("<!--")).trimEnd();
  return text;
}

/** 봇의 글은 상태 알림이고, 봇의 지적은 스레드에 있다. `@codex review` 는 리뷰를 부탁하는 말이다. */
export function isForReader(raw: RawComment): boolean {
  const text = withoutMarkers(raw.body ?? "");
  return text !== "" && raw.author?.__typename !== "Bot" && !/^@[\w-]+ review$/i.test(text);
}

interface RawConversation {
  commits?: { nodes?: Array<{ commit?: { committedDate?: string } }> };
  reviews?: { pageInfo?: { hasPreviousPage?: boolean }; nodes?: RawComment[] };
  comments?: { pageInfo?: { hasPreviousPage?: boolean }; nodes?: RawComment[] };
}

const lastCommitAt = (pull: RawConversation): string => pull.commits?.nodes?.[0]?.commit?.committedDate ?? "";

/** 마지막 커밋 뒤에 사람이 쓴 리뷰와 댓글이다. 그 앞의 글은 커밋이 이미 답했을 수 있다. */
function newComments(pull: RawConversation): RawComment[] {
  const since = lastCommitAt(pull);
  return [...(pull.reviews?.nodes ?? []), ...(pull.comments?.nodes ?? [])]
    .filter((comment) => (comment.createdAt ?? "") > since && isForReader(comment))
    .sort((left, right) => left.createdAt!.localeCompare(right.createdAt!));
}

interface RawPullRequest extends RawConversation {
  number?: number;
  title?: string;
  url?: string;
  isDraft?: boolean;
  updatedAt?: string;
  reviewDecision?: string | null;
  mergeable?: string;
  repository?: { nameWithOwner?: string; isArchived?: boolean };
  author?: { login?: string } | null;
  commits?: { nodes?: Array<{ commit?: { committedDate?: string; statusCheckRollup?: { state?: string } | null } }> };
  reviewThreads?: { nodes?: Array<{ isResolved?: boolean }> };
}

function pullRequest(raw: RawPullRequest): GitHubPullRequest | null {
  if (typeof raw?.number !== "number" || typeof raw.url !== "string" || !raw.url.startsWith("https://github.com/")) return null;
  const threads = raw.reviewThreads?.nodes;
  return {
    number: raw.number,
    title: raw.title ?? "",
    url: raw.url,
    repository: raw.repository?.nameWithOwner ?? "",
    isDraft: raw.isDraft === true,
    updatedAt: raw.updatedAt ?? "",
    author: raw.author?.login ?? null,
    checks: raw.commits?.nodes?.[0]?.commit?.statusCheckRollup?.state ?? null,
    reviewDecision: raw.reviewDecision ?? null,
    unresolvedThreads: threads ? threads.filter((thread) => thread.isResolved === false).length : null,
    newComments: newComments(raw).length,
    conflict: raw.mergeable === "CONFLICTING",
  };
}

/** GraphQL 응답을 패널용 값으로 바꾼다. 모르는 항목(다른 종류의 검색 결과 등)은 버린다. */
export function parseSummary(json: string): GitHubSummary {
  const data = (JSON.parse(json) as { data?: { viewer?: { login?: string; pullRequests?: { totalCount?: number; nodes?: RawPullRequest[] } }; reviewRequests?: { nodes?: RawPullRequest[] } } }).data;
  const list = (nodes: RawPullRequest[] | undefined) => (nodes ?? []).map(pullRequest).filter((item): item is GitHubPullRequest => item !== null);
  const mine = data?.viewer?.pullRequests;
  const more = (mine?.totalCount ?? 0) - (mine?.nodes?.length ?? 0);
  return {
    login: data?.viewer?.login ?? "",
    // 보관한 저장소의 PR 은 고칠 수도 닫을 수도 없다.
    myPullRequests: list(mine?.nodes?.filter((pull) => !pull.repository?.isArchived)),
    ...(more > 0 ? { morePullRequests: more } : {}),
    reviewRequests: list(data?.reviewRequests?.nodes),
  };
}

export async function readGitHubSummary(run: GhRunner = runGh): Promise<GitHubSummary> {
  return parseSummary(await run(["api", "graphql", "-f", `query=${SUMMARY_QUERY}`]));
}

/** `https://github.com/<owner>/<name>/pull/<number>` 만 받는다. 회사 관리 계정의 이름에는 `_` 가 있다. */
export function parsePullRequestUrl(url: unknown): { owner: string; name: string; number: number } | null {
  const match = typeof url === "string" ? /^https:\/\/github\.com\/([A-Za-z0-9_-]+)\/([A-Za-z0-9._-]+)\/pull\/(\d+)$/.exec(url) : null;
  return match ? { owner: match[1]!, name: match[2]!, number: Number(match[3]) } : null;
}

function clip(text: string, max: number): string {
  return text.length > max ? `${text.slice(0, max)}…(생략)` : text;
}

interface RawCheckContext {
  name?: string;
  conclusion?: string | null;
  detailsUrl?: string | null;
  context?: string;
  state?: string;
  targetUrl?: string | null;
}

const FAILED_CONTEXTS = new Set(["FAILURE", "ERROR", "TIMED_OUT", "STARTUP_FAILURE", "ACTION_REQUIRED", "CANCELLED"]);

/** 실패한 CI 검사, 해결되지 않은 리뷰 코멘트, 마지막 커밋 뒤의 글로 새 스레드의 첫 메시지를 만든다. 보내기는 사용자가 한다. */
export function reviewPrompt(json: string): string {
  const pull = (JSON.parse(json) as {
    data?: {
      repository?: {
        pullRequest?: RawConversation & {
          url?: string;
          title?: string;
          mergeable?: string;
          baseRefName?: string;
          headRefName?: string;
          commits?: { nodes?: Array<{ commit?: { statusCheckRollup?: { state?: string; contexts?: { totalCount?: number; nodes?: RawCheckContext[] } } | null } }> };
          reviewThreads?: {
            totalCount?: number;
            nodes?: Array<{
              isResolved?: boolean;
              path?: string;
              line?: number | null;
              comments?: { totalCount?: number; nodes?: Array<{ author?: { login?: string } | null; body?: string }> };
            }>;
          };
        };
      };
    };
  }).data?.repository?.pullRequest;
  if (!pull?.url) throw new Error("PR 을 찾을 수 없습니다.");
  const threads = pull.reviewThreads?.nodes ?? [];
  const open = threads.filter((thread) => thread.isResolved === false);
  const written = newComments(pull);
  const rollup = pull.commits?.nodes?.[0]?.commit?.statusCheckRollup;
  const contexts = rollup?.contexts;
  const checks = contexts?.nodes ?? [];
  const failed = checks.filter((check) => FAILED_CONTEXTS.has(check.conclusion ?? check.state ?? ""));
  // 실패한 검사가 읽은 쪽에 없을 수 있다. 그래도 CI 전체의 상태는 실패이다.
  const ciFailed = failed.length > 0 || rollup?.state === "FAILURE" || rollup?.state === "ERROR";
  // 충돌한 PR 은 검사를 시작하지 않는다. 그래서 먼저 고친다.
  const conflict = pull.mergeable === "CONFLICTING";
  const asks = [...(conflict ? [`대상 브랜치 ${pull.baseRefName ?? ""} 와의 충돌을 고쳐 주세요. origin 에서 새로 가져와 합치세요.`] : []), ...(ciFailed ? ["실패한 CI 검사의 원인을 찾아 고쳐 주세요."] : []), ...(open.length || written.length || !(ciFailed || conflict) ? ["해결되지 않은 리뷰 코멘트를 확인하고 반영해 주세요."] : [])];
  const lines = [`다음 PR 의 ${asks.join(" ")}`, `PR: ${pull.url} (${pull.title ?? ""})`, ...(pull.headRefName ? [t("shared.branchLine", { branch: pull.headRefName })] : []), ""];
  if (ciFailed) {
    lines.push("실패한 CI 검사:", ...(failed.length ? [] : ["(읽은 검사 중에는 없습니다. PR 에서 확인하세요.)"]), ...failed.map((check) => `- ${clip(check.name ?? check.context ?? "?", MAX_CHECK_NAME_CHARS)} ${check.detailsUrl ?? check.targetUrl ?? ""}`.trim()));
    if ((contexts?.totalCount ?? checks.length) > checks.length) lines.push(`(검사 ${contexts?.totalCount}개 중 앞의 ${checks.length}개만 읽었습니다. 나머지는 PR 에서 확인하세요.)`);
    lines.push("");
  }
  if (open.length + written.length === 0) lines.push("(해결되지 않은 리뷰 코멘트가 없습니다.)");
  open.forEach((thread, index) => {
    lines.push(`${index + 1}. ${thread.path ?? "(파일 없음)"}${thread.line ? `:${thread.line}` : ""}`);
    const comments = thread.comments?.nodes ?? [];
    for (const comment of comments) {
      lines.push(`${comment.author?.login ?? "?"}: ${clip((comment.body ?? "").trim(), MAX_COMMENT_CHARS)}`);
    }
    // 한 번에 읽는 개수보다 많으면 빠진 것이 있다고 적는다. 에이전트가 이것이 전부라고 여기지 않게 한다.
    const total = thread.comments?.totalCount ?? comments.length;
    if (total > comments.length) {
      lines.push(`(이 스레드의 코멘트 ${total}개 중 앞의 ${comments.length}개만 넣었습니다. 나머지는 PR 에서 확인하세요.)`);
    }
    lines.push("");
  });
  const totalThreads = pull.reviewThreads?.totalCount ?? threads.length;
  if (totalThreads > threads.length) {
    lines.push(`(리뷰 스레드 ${totalThreads}개 중 앞의 ${threads.length}개만 읽었습니다. 나머지는 PR 에서 확인하세요.)`);
  }
  if (written.length) lines.push("마지막 커밋 뒤에 온 리뷰와 댓글:");
  for (const comment of written) lines.push(`${comment.author?.login ?? "?"}: ${clip(withoutMarkers(comment.body!), REVIEW_CHARS)}`, "");
  if ([pull.reviews, pull.comments].some((page) => page?.pageInfo?.hasPreviousPage && (page.nodes?.[0]?.createdAt ?? "") > lastCommitAt(pull))) {
    lines.push("(최근 리뷰 10개와 댓글 10개만 읽었습니다. 나머지는 PR 에서 확인하세요.)");
  }
  return clip(lines.join("\n").trim(), MAX_PROMPT_CHARS);
}

/** `cwd` 는 PR 의 저장소에 맞는 작업 폴더이다. 그 저장소의 작업 트리에서 PR 의 브랜치를 꺼내 둔 폴더를 찾는다. */
export async function readReviewPrompt(url: unknown, cwd: unknown, run: GhRunner = runGh): Promise<PullRequestHandoff> {
  const target = parsePullRequestUrl(url);
  if (!target) throw new Error("GitHub PR 주소가 아닙니다.");
  const json = await run([
    "api", "graphql",
    "-f", `query=${THREADS_QUERY}`,
    "-f", `owner=${target.owner}`,
    "-f", `name=${target.name}`,
    "-F", `number=${target.number}`,
  ]);
  const pull = (JSON.parse(json) as { data?: { repository?: { pullRequest?: { headRefName?: string; isCrossRepository?: boolean } } } }).data?.repository?.pullRequest;
  // 포크의 브랜치는 이름이 같아도 이 저장소의 브랜치가 아니다.
  const known = typeof cwd === "string" && pull?.headRefName && !pull.isCrossRepository;
  return { text: reviewPrompt(json), folder: known ? await branchFolder(cwd, pull.headRefName!).catch(() => null) : null };
}

// ---- GitHub Project (R11) ----

/** `owner/번호` 또는 `https://github.com/(users|orgs)/<owner>/projects/<번호>` 를 받는다. 주소 뒤의 보기 경로는 무시한다. */
export function parseProjectRef(input: unknown): { owner: string; number: number } | null {
  if (typeof input !== "string") return null;
  const text = input.trim();
  const match =
    /^([A-Za-z0-9_-]+)\/(\d+)$/.exec(text) ?? /^https:\/\/github\.com\/(?:users|orgs)\/([A-Za-z0-9_-]+)\/projects\/(\d+)(?:[/?#].*)?$/.exec(text);
  const number = match ? Number(match[2]) : 0;
  return match && number > 0 ? { owner: match[1]!, number } : null;
}

/** User 와 Organization 이 모두 `ProjectV2Owner` 이다. 그래서 소유자 종류를 몰라도 한 쿼리로 읽는다. */
const PROJECT_QUERY = `query($owner: String!, $number: Int!, $first: Int!, $cursor: String) {
  repositoryOwner(login: $owner) {
    ... on ProjectV2Owner {
      projectV2(number: $number) {
        title url
        items(first: $first, after: $cursor) {
          pageInfo { hasNextPage endCursor }
          nodes {
            fieldValueByName(name: "Status") { ... on ProjectV2ItemFieldSingleSelectValue { name } }
            content {
              __typename
              ... on Issue { number title url state repository { nameWithOwner } }
              ... on PullRequest { number title url state repository { nameWithOwner } }
              ... on DraftIssue { title }
            }
          }
        }
      }
    }
  }
}`;

interface RawProjectItem {
  fieldValueByName?: { name?: string } | null;
  content?: {
    __typename?: string;
    number?: number;
    title?: string;
    url?: string;
    state?: string;
    repository?: { nameWithOwner?: string };
  } | null;
}

interface ProjectPage {
  title: string;
  url: string;
  items: GitHubProjectItem[];
  closedCount: number;
  nextCursor: string | null;
}

/** 항목 하나를 패널용 값으로 바꾼다. 닫힌 항목은 "closed", 모르는 항목(권한 없는 항목 등)은 null 이다. */
function projectItem(raw: RawProjectItem): GitHubProjectItem | "closed" | null {
  const content = raw?.content;
  const status = raw?.fieldValueByName?.name ?? null;
  if (content?.__typename === "DraftIssue") {
    return { kind: "draft", title: content.title ?? "", url: null, repository: null, number: null, status };
  }
  if (content?.__typename !== "Issue" && content?.__typename !== "PullRequest") return null;
  if (typeof content.number !== "number" || typeof content.url !== "string" || !content.url.startsWith("https://github.com/")) return null;
  if (content.state !== "OPEN") return "closed";
  return {
    kind: content.__typename === "Issue" ? "issue" : "pullRequest",
    title: content.title ?? "",
    url: content.url,
    repository: content.repository?.nameWithOwner ?? null,
    number: content.number,
    status,
  };
}

/** Project 쿼리의 한 페이지를 읽는다. Project 가 없으면 오류이다. */
export function parseProjectPage(json: string): ProjectPage {
  const project = (JSON.parse(json) as {
    data?: {
      repositoryOwner?: {
        projectV2?: {
          title?: string;
          url?: string;
          items?: { pageInfo?: { hasNextPage?: boolean; endCursor?: string | null }; nodes?: RawProjectItem[] };
        } | null;
      } | null;
    };
  }).data?.repositoryOwner?.projectV2;
  if (!project) throw new Error("Project 를 찾을 수 없습니다. 주소와 `read:project` 권한을 확인하세요.");
  const items: GitHubProjectItem[] = [];
  let closedCount = 0;
  for (const raw of project.items?.nodes ?? []) {
    const item = projectItem(raw);
    if (item === "closed") closedCount += 1;
    else if (item) items.push(item);
  }
  const pageInfo = project.items?.pageInfo;
  return {
    title: project.title ?? "",
    url: project.url ?? "",
    items,
    closedCount,
    nextCursor: pageInfo?.hasNextPage && pageInfo.endCursor ? pageInfo.endCursor : null,
  };
}

/** Project 의 항목을 페이지를 넘기며 읽는다. 한도를 넘으면 `truncated` 이다. */
export async function readProject(input: unknown, run: GhRunner = runGh): Promise<GitHubProject> {
  const target = parseProjectRef(input);
  if (!target) throw new Error("Project 는 `owner/번호` 또는 github.com 의 Project 주소로 적으세요.");
  const project: GitHubProject = { title: "", url: "", items: [], closedCount: 0, truncated: false };
  let cursor: string | null = null;
  for (let page = 0; page < MAX_PROJECT_PAGES; page += 1) {
    const args = [
      "api", "graphql",
      "-f", `query=${PROJECT_QUERY}`,
      "-f", `owner=${target.owner}`,
      "-F", `number=${target.number}`,
      "-F", `first=${PROJECT_PAGE_SIZE}`,
    ];
    if (cursor) args.push("-f", `cursor=${cursor}`);
    const read = parseProjectPage(await run(args));
    project.title = read.title;
    project.url = read.url;
    project.items.push(...read.items);
    project.closedCount += read.closedCount;
    cursor = read.nextCursor;
    if (!cursor) return project;
  }
  project.truncated = true;
  return project;
}
