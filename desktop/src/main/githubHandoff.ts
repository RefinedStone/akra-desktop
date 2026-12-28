import { stripVTControlCharacters } from "node:util";

import type { GitHubCheckExcerpt, GitHubFailedCheck, GitHubHandoffPage, GitHubReviewComment } from "../shared/githubHandoff";
import { t } from "../shared/i18n";
import { type GhRunner, isForReader, parsePullRequestUrl, type RawComment, REVIEW_CHARS, runGh, runGhTail, withoutMarkers } from "./githubService";

const FAILED_CHECKS = new Set(["failure", "cancelled", "timed_out", "action_required", "startup_failure"]);
const CHECK_PAGE_SIZE = 100;
const MAX_REVIEW_ITEMS = 50;
const LOG_CHARS = 6_000;
/** 앞에서 실패한 시험 하나에 쓰는 글자 수이다. 나머지는 단계의 끝부분이다. */
const FAILED_TEST_CHARS = 2_000;
const REVIEWS_QUERY = `query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      headRefOid
      reviews(last: 20) {
        pageInfo { hasPreviousPage }
        nodes { author { __typename login } body url createdAt: submittedAt }
      }
      comments(last: 20) {
        pageInfo { hasPreviousPage }
        nodes { author { __typename login } body url createdAt }
      }
      reviewThreads(last: 50) {
        pageInfo { hasPreviousPage }
        nodes {
          isResolved path line
          comments(first: 10) {
            pageInfo { hasNextPage }
            nodes { author { __typename login } body url }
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
  readonly pageInfo?: { readonly hasNextPage?: boolean; readonly hasPreviousPage?: boolean };
  readonly nodes?: readonly T[];
}

interface RawReviewThread {
  readonly isResolved?: boolean;
  readonly path?: string;
  readonly line?: number | null;
  readonly comments?: ReviewConnection<RawComment>;
}

function handoffTarget(prUrl: unknown, headOid: unknown): Target {
  const target = parsePullRequestUrl(prUrl);
  if (!target || target.name === "." || target.name === ".." || !Number.isSafeInteger(target.number) || target.number < 1 ||
      typeof headOid !== "string" || !/^[a-f0-9]{40}(?:[a-f0-9]{24})?$/.test(headOid)) {
    throw new Error(t("main.handoffInvalid"));
  }
  return { ...target, repo: target.owner + "/" + target.name, headOid };
}

async function requirePrHead(target: Target, run: GhRunner): Promise<void> {
  const args = ["pr", "view", String(target.number), "--repo", target.repo, "--json", "headRefOid"];
  if ((JSON.parse(await run(args)) as { headRefOid?: string }).headRefOid !== target.headOid) {
    throw new Error(t("main.pullRequestMoved"));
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
  return { id: raw.id, name: cleanText(raw.name).slice(0, 240), url: raw.details_url, cancelled: raw.conclusion === "cancelled", runId: match[2]!, jobId: match[3]! };
}

export async function readFailedChecks(prUrl: unknown, headOid: unknown, run: GhRunner = runGh): Promise<GitHubHandoffPage<GitHubFailedCheck>> {
  const target = handoffTarget(prUrl, headOid);
  await requirePrHead(target, run);
  const path = "repos/" + target.repo + "/commits/" + target.headOid + "/check-runs?per_page=" + CHECK_PAGE_SIZE;
  const data = JSON.parse(await run(["api", path])) as { total_count?: number; check_runs?: RawCheck[] };
  if (!Array.isArray(data.check_runs)) throw new Error(t("main.checksUnreadable"));
  const checks = data.check_runs.flatMap(raw => checkJob(raw, target) ?? []);
  // GitHub 는 최근 것부터 준다. 그러면 다른 작업의 결과만 모으는 마지막 작업("CI Gate")이 맨 위에 온다. 그 기록에는 원인이 없다.
  checks.sort((left, right) => left.id - right.id);
  const items = checks.map(({ id, name, url, cancelled }) => ({ id, name, url, cancelled }));
  return { items, truncated: (data.total_count ?? 0) > data.check_runs.length };
}

/**
 * 작업의 기록에서 실패한 단계만 고른다. `gh` 는 `--log-failed` 에도 작업 전체를 줄 때가 많다 (단계 이름이 `UNKNOWN STEP` 이다).
 * 그 끝에는 산출물 올리기와 정리의 기록만 있다.
 * shortcut: 실패를 넘기는 단계(`continue-on-error`)가 앞에서 실패했으면 그 단계를 고른다. 필요하면 단계의 결과를 API 로 읽는다.
 */
export function failureExcerpt(log: string): string {
  // 줄마다 작업, 단계, 시각이 붙어 있고, 색을 바꾸는 글자는 `^[` 로 적혀 있다.
  const text = cleanText(log).replace(/^[^\t\n]*\t[^\t\n]*\t(?:\ufeff?\d{4}-\d\d-\d\dT[\d:.]+Z ?)?/gm, "").replace(/\^\[\[[\d;]*m/g, "");
  const error = text.search(/^##\[error\]/m);
  const next = error < 0 ? -1 : text.indexOf("\n##[group]Run ", error);
  const failing = text.slice(error < 0 ? 0 : text.lastIndexOf("\n##[group]Run ", error) + 1, next < 0 ? undefined : next);
  // 이 단계의 마지막 오류 줄까지이다. 마지막 단계이면 그 뒤에 정리의 기록이 이어진다.
  const stop = error < 0 ? -1 : failing.indexOf("\n", failing.lastIndexOf("\n##[error]") + 1);
  const step = (stop < 0 ? failing : failing.slice(0, stop)).trim();
  const end = (length: number) => step.slice(-length).replace(/^[\udc00-\udfff]/, "");
  if (step.length <= LOG_CHARS) return step;
  // Node 의 시험(TAP)은 실패한 시험을 끝에 다시 적지 않는다.
  const failed = /^ *not ok .*(?:\n(?! *(?:not )?ok ).*){0,40}/m.exec(step);
  const head = failed && failed.index < step.length - LOG_CHARS ? failed[0].slice(0, FAILED_TEST_CHARS).replace(/[\ud800-\udbff]$/, "") + `\n${t("main.cutOff")}\n` : "";
  return head + end(LOG_CHARS - head.length);
}

export async function readCheckExcerpt(prUrl: unknown, headOid: unknown, id: unknown, run: GhRunner = runGh, tail: GhRunner = runGhTail): Promise<GitHubCheckExcerpt> {
  const target = handoffTarget(prUrl, headOid);
  if (typeof id !== "number" || !Number.isSafeInteger(id) || id < 1) throw new Error(t("main.checkIdInvalid"));
  const check = checkJob(JSON.parse(await run(["api", "repos/" + target.repo + "/check-runs/" + id])) as RawCheck, target);
  if (!check || check.id !== id) throw new Error(t("main.checkLogMissing"));
  const raw = await tail(["run", "view", check.runId, "--repo", target.repo, "--job", check.jobId, "--log-failed"]);
  await requirePrHead(target, run);
  const text = failureExcerpt(raw);
  if (!text) throw new Error(t("main.checkLogEmpty"));
  return { id: check.id, name: check.name, url: check.url, text };
}

function reviewComment(raw: RawComment, target: Target, location: string | null): GitHubReviewComment | null {
  if (typeof raw.url !== "string" || typeof raw.body !== "string") return null;
  const [prUrl, fragment, ...rest] = raw.url.split("#");
  if (rest.length || !fragment || !/^(discussion_r\d+|pullrequestreview-\d+|issuecomment-\d+)$/.test(fragment) ||
      prUrl!.toLowerCase() !== "https://github.com/" + target.repo.toLowerCase() + "/pull/" + target.number) return null;
  const text = withoutMarkers(cleanText(raw.body));
  if (!text) return null;
  return { url: raw.url, author: raw.author?.login ?? "", location,
    text: text.length > REVIEW_CHARS ? text.slice(0, REVIEW_CHARS) + t("main.cutOff") : text };
}

/** 스레드 하나는 한 묶음이다. 답글이 처음 의견을 고치거나 답할 수 있다. */
function reviewThread(thread: RawReviewThread, target: Target): GitHubReviewComment | null {
  const location = thread.path ? thread.path + (thread.line ? ":" + thread.line : "") : null;
  const [first, ...replies] = (thread.comments?.nodes ?? []).flatMap(comment => reviewComment(comment, target, location) ?? []);
  return first ? { ...first, text: [first.text, ...replies.map(reply => [t("main.reply"), reply.author].filter(Boolean).join(" · ") + "\n" + reply.text)].join("\n\n") } : null;
}

/** 지금 고칠 의견이다: 해결하지 않은 스레드, 그다음에 사람이 쓴 리뷰와 PR 대화의 글을 새것부터. */
export async function readReviewComments(prUrl: unknown, headOid: unknown, run: GhRunner = runGh): Promise<GitHubHandoffPage<GitHubReviewComment>> {
  const target = handoffTarget(prUrl, headOid);
  const args = ["api", "graphql", "-f", "query=" + REVIEWS_QUERY,
    "-f", "owner=" + target.owner, "-f", "name=" + target.name, "-F", "number=" + target.number];
  const data = JSON.parse(await run(args)) as {
    errors?: unknown[];
    data?: { repository?: { pullRequest?: { headRefOid?: string; reviews?: ReviewConnection<RawComment>; comments?: ReviewConnection<RawComment>; reviewThreads?: ReviewConnection<RawReviewThread> } } };
  };
  const pull = data.data?.repository?.pullRequest;
  if (!pull || data.errors?.length) throw new Error(t("main.reviewsUnreadable"));
  if (pull.headRefOid !== target.headOid) throw new Error(t("main.pullRequestMoved"));

  const threads = pull.reviewThreads?.nodes ?? [];
  const open = threads.filter(thread => !thread.isResolved);
  const written = [...pull.reviews?.nodes ?? [], ...pull.comments?.nodes ?? []].filter(isForReader)
    .sort((left, right) => (right.createdAt ?? "").localeCompare(left.createdAt ?? ""));
  const items = [
    ...open.map(thread => reviewThread(thread, target)),
    ...written.map(comment => reviewComment(comment, target, null)),
  ].filter((item): item is GitHubReviewComment => item !== null);
  const truncated = [pull.reviews, pull.comments, pull.reviewThreads].some(page => page?.pageInfo?.hasPreviousPage) ||
    open.some(thread => thread.comments?.pageInfo?.hasNextPage) || items.length > MAX_REVIEW_ITEMS;
  return { items: items.slice(0, MAX_REVIEW_ITEMS), truncated, resolved: threads.length - open.length };
}
