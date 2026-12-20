import { stripVTControlCharacters } from "node:util";

import type { GitHubCheckExcerpt, GitHubFailedCheck, GitHubHandoffPage, GitHubReviewComment } from "../shared/githubHandoff";
import { type GhRunner, parsePullRequestUrl, runGh, runGhTail } from "./githubService";

const FAILED_CHECKS = new Set(["failure", "cancelled", "timed_out", "action_required", "startup_failure"]);
const CHECK_PAGE_SIZE = 100;
const MAX_REVIEW_ITEMS = 50;
const LOG_TAIL_CHARS = 6_000;
const REVIEW_CHARS = 2_000;
const REVIEWS_QUERY = `query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      headRefOid
      reviews(first: 20) {
        pageInfo { hasNextPage }
        nodes { author { login } body url }
      }
      reviewThreads(first: 20) {
        pageInfo { hasNextPage }
        nodes {
          path line
          comments(first: 5) {
            pageInfo { hasNextPage }
            nodes { author { login } body url }
          }
        }
      }
    }
  }
}`;

interface Target {
  readonly owner: string;
  readonly name: string;
  readonly number: number;
  readonly repo: string;
  readonly headOid: string;
}

interface RawCheck {
  readonly app?: { readonly slug?: unknown } | null;
  readonly id?: unknown;
  readonly name?: unknown;
  readonly head_sha?: unknown;
  readonly conclusion?: unknown;
  readonly details_url?: unknown;
}

interface ReviewConnection<T> {
  readonly pageInfo?: { readonly hasNextPage?: boolean };
  readonly nodes?: readonly T[];
}

interface RawComment {
  readonly author?: { readonly login?: string } | null;
  readonly body?: string;
  readonly url?: string;
}

interface RawReviewThread {
  readonly path?: string;
  readonly line?: number | null;
  readonly comments?: ReviewConnection<RawComment>;
}

function handoffTarget(prUrl: unknown, headOid: unknown): Target {
  const target = parsePullRequestUrl(prUrl);
  if (!target || target.name === "." || target.name === ".." || !Number.isSafeInteger(target.number) || target.number < 1 ||
      typeof headOid !== "string" || !/^[a-f0-9]{40}(?:[a-f0-9]{24})?$/.test(headOid)) {
    throw new Error("PR 주소 또는 검토할 커밋이 올바르지 않습니다.");
  }
  return { ...target, repo: target.owner + "/" + target.name, headOid };
}

async function requirePrHead(target: Target, run: GhRunner): Promise<void> {
  const args = ["pr", "view", String(target.number), "--repo", target.repo, "--json", "headRefOid"];
  if ((JSON.parse(await run(args)) as { headRefOid?: string }).headRefOid !== target.headOid) {
    throw new Error("PR의 커밋이 바뀌었습니다. 변경 패널을 새로 고치세요.");
  }
}

function cleanText(text: string): string {
  return stripVTControlCharacters(text).replace(/\r\n?/g, "\n").replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f]/g, "");
}

function checkJob(raw: RawCheck, target: Target) {
  if (raw.app?.slug !== "github-actions" || typeof raw.id !== "number" || !Number.isSafeInteger(raw.id) || raw.id < 1 ||
      typeof raw.name !== "string" || !raw.name.trim() || raw.head_sha !== target.headOid ||
      typeof raw.conclusion !== "string" || !FAILED_CHECKS.has(raw.conclusion) || typeof raw.details_url !== "string") return null;
  const match = /^https:\/\/github\.com\/([^/]+\/[^/]+)\/actions\/runs\/([1-9]\d*)\/job\/([1-9]\d*)$/.exec(raw.details_url);
  if (!match || match[1]!.toLowerCase() !== target.repo.toLowerCase()) return null;
  return { id: raw.id, name: cleanText(raw.name).slice(0, 240), url: raw.details_url, runId: match[2]!, jobId: match[3]! };
}

export async function readFailedChecks(prUrl: unknown, headOid: unknown, run: GhRunner = runGh): Promise<GitHubHandoffPage<GitHubFailedCheck>> {
  const target = handoffTarget(prUrl, headOid);
  await requirePrHead(target, run);
  const path = "repos/" + target.repo + "/commits/" + target.headOid + "/check-runs?per_page=" + CHECK_PAGE_SIZE;
  const data = JSON.parse(await run(["api", path])) as { total_count?: number; check_runs?: RawCheck[] };
  if (!Array.isArray(data.check_runs)) throw new Error("검사 목록을 읽지 못했습니다.");
  const items = data.check_runs.flatMap(raw => {
    const check = checkJob(raw, target);
    return check ? [{ id: check.id, name: check.name, url: check.url }] : [];
  });
  return { items, truncated: (data.total_count ?? 0) > data.check_runs.length };
}

export async function readCheckExcerpt(prUrl: unknown, headOid: unknown, id: unknown, run: GhRunner = runGh, tail: GhRunner = runGhTail): Promise<GitHubCheckExcerpt> {
  const target = handoffTarget(prUrl, headOid);
  if (typeof id !== "number" || !Number.isSafeInteger(id) || id < 1) throw new Error("검사 ID가 올바르지 않습니다.");
  const check = checkJob(JSON.parse(await run(["api", "repos/" + target.repo + "/check-runs/" + id])) as RawCheck, target);
  if (!check || check.id !== id) throw new Error("이 커밋의 GitHub Actions 실패 기록을 찾지 못했습니다.");
  const raw = await tail(["run", "view", check.runId, "--repo", target.repo, "--job", check.jobId, "--log-failed"]);
  await requirePrHead(target, run);
  const text = cleanText(raw).trimEnd().slice(-LOG_TAIL_CHARS).replace(/^[\udc00-\udfff]/, "");
  if (!text.trim()) throw new Error("이 검사에서 읽을 수 있는 실패 로그가 없습니다.");
  return { id: check.id, name: check.name, url: check.url, text };
}

function reviewComment(raw: RawComment, target: Target, location: string | null): GitHubReviewComment | null {
  if (typeof raw.url !== "string" || typeof raw.body !== "string") return null;
  const [prUrl, fragment, ...rest] = raw.url.split("#");
  if (rest.length || !fragment || !/^(discussion_r\d+|pullrequestreview-\d+)$/.test(fragment) ||
      prUrl!.toLowerCase() !== "https://github.com/" + target.repo.toLowerCase() + "/pull/" + target.number) return null;
  const text = cleanText(raw.body).trim();
  if (!text) return null;
  return { url: raw.url, author: raw.author?.login ?? "", location,
    text: text.length > REVIEW_CHARS ? text.slice(0, REVIEW_CHARS) + "…(생략)" : text };
}

export async function readReviewComments(prUrl: unknown, headOid: unknown, run: GhRunner = runGh): Promise<GitHubHandoffPage<GitHubReviewComment>> {
  const target = handoffTarget(prUrl, headOid);
  const args = ["api", "graphql", "-f", "query=" + REVIEWS_QUERY,
    "-f", "owner=" + target.owner, "-f", "name=" + target.name, "-F", "number=" + target.number];
  const data = JSON.parse(await run(args)) as {
    errors?: unknown[];
    data?: { repository?: { pullRequest?: { headRefOid?: string; reviews?: ReviewConnection<RawComment>; reviewThreads?: ReviewConnection<RawReviewThread> } } };
  };
  const pull = data.data?.repository?.pullRequest;
  if (!pull || data.errors?.length) throw new Error("PR 리뷰를 읽지 못했습니다.");
  if (pull.headRefOid !== target.headOid) throw new Error("PR의 커밋이 바뀌었습니다. 변경 패널을 새로 고치세요.");

  const threads = pull.reviewThreads?.nodes ?? [];
  const items = [
    ...(pull.reviews?.nodes ?? []).map(review => reviewComment(review, target, null)),
    ...threads.flatMap(thread =>
      (thread.comments?.nodes ?? []).map(comment => reviewComment(comment, target,
        thread.path ? thread.path + (thread.line ? ":" + thread.line : "") : null))),
  ].filter((item): item is GitHubReviewComment => item !== null);
  const truncated = Boolean(pull.reviews?.pageInfo?.hasNextPage || pull.reviewThreads?.pageInfo?.hasNextPage ||
    threads.some(thread => thread.comments?.pageInfo?.hasNextPage) || items.length > MAX_REVIEW_ITEMS);
  return { items: items.slice(0, MAX_REVIEW_ITEMS), truncated };
}
