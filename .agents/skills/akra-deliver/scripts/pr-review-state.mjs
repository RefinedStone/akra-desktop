#!/usr/bin/env node
// Collects every review signal of an Akra PR in one JSON object (plan 46 §6.3): the PR head and merge state,
// conversation comments, reviews, line comments, and unresolved review threads with their ids. It does not
// filter by author: bots and the RefinedStone deep review both count. It only reads, with the default `gh` login.
// Usage: node .agents/skills/akra-deliver/scripts/pr-review-state.mjs <pr> [--repo <owner/name>] [--since <ISO time>]
// Exit 0 ok, 1 error.
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const BODY_LIMIT = 1200;
// Every page of review threads: `gh api graphql --paginate` follows pageInfo through $endCursor.
const THREADS = `query($owner:String!,$name:String!,$number:Int!,$endCursor:String){repository(owner:$owner,name:$name){
  pullRequest(number:$number){reviewThreads(first:100,after:$endCursor){nodes{id isResolved isOutdated path line
  comments(first:1){nodes{author{login} body url createdAt}}} pageInfo{hasNextPage endCursor}}}}}`;

function ghJson(args) {
  return JSON.parse(execFileSync("gh", args, { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 }));
}

/** Hidden HTML comments (bot state) removed, whitespace folded, and cut to BODY_LIMIT characters. */
export function shortBody(body) {
  const text = (body ?? "").replace(/<!--[\s\S]*?-->/g, "").replace(/\n{3,}/g, "\n\n").trim();
  return text.length <= BODY_LIMIT ? text : `${text.slice(0, BODY_LIMIT)}… (${text.length} characters; open the url)`;
}

/** Items written or edited after `since`, compared as times: GitHub writes UTC, a caller may pass a local offset. */
const after = (since) => (item) => since === null || Date.parse(item.at) > since;

export function collectReviewState({ repo, number, since: sinceText = null, gh = ghJson }) {
  const since = sinceText === null ? null : Date.parse(sinceText);
  if (Number.isNaN(since)) throw new Error(`--since ${sinceText} is not an ISO time`);
  const [owner, name] = repo.split("/");
  const pr = gh(["pr", "view", String(number), "--repo", repo, "--json",
    "number,url,state,headRefOid,headRefName,baseRefName,mergeStateStatus,mergeable"]);
  const pages = (path) => gh(["api", "--paginate", "--slurp", path]).flat();
  const conversation = pages(`repos/${repo}/issues/${number}/comments`)
    .map((c) => ({ author: c.user?.login, at: c.updated_at ?? c.created_at, url: c.html_url, body: shortBody(c.body) }))
    .filter(after(since));
  const reviews = pages(`repos/${repo}/pulls/${number}/reviews`)
    .map((r) => ({ author: r.user?.login, state: r.state, at: r.submitted_at, url: r.html_url, body: shortBody(r.body) }))
    .filter(after(since));
  const lineComments = pages(`repos/${repo}/pulls/${number}/comments`)
    .map((c) => ({ id: c.id, author: c.user?.login, path: c.path, line: c.line ?? c.original_line, at: c.updated_at ?? c.created_at,
      reply_to: c.in_reply_to_id ?? null, url: c.html_url, body: shortBody(c.body) }))
    .filter(after(since));
  const threads = gh(["api", "graphql", "--paginate", "--slurp", "-f", `query=${THREADS}`, "-F", `owner=${owner}`,
    "-F", `name=${name}`, "-F", `number=${number}`]).flatMap((page) => page.data.repository.pullRequest.reviewThreads.nodes);
  const unresolved = threads.filter((t) => !t.isResolved).map((t) => {
    const first = t.comments.nodes[0] ?? {};
    return { id: t.id, path: t.path, line: t.line, outdated: t.isOutdated, author: first.author?.login,
      url: first.url, body: shortBody(first.body) };
  });
  return {
    pr: { number: pr.number, url: pr.url, state: pr.state, head: pr.headRefOid, branch: pr.headRefName,
      base: pr.baseRefName, merge_state: pr.mergeStateStatus, mergeable: pr.mergeable },
    since: sinceText,
    counts: { conversation: conversation.length, reviews: reviews.length, line_comments: lineComments.length,
      unresolved_threads: unresolved.length },
    unresolved_threads: unresolved,
    conversation,
    reviews,
    line_comments: lineComments,
  };
}

function option(argv, name) {
  const index = argv.indexOf(name);
  return index >= 0 ? argv[index + 1] : null;
}

function main(argv) {
  const number = Number(argv.find((arg) => /^\d+$/.test(arg)));
  if (argv.includes("--help") || !number) {
    console.error("Usage: node .agents/skills/akra-deliver/scripts/pr-review-state.mjs <pr> [--repo <owner/name>] [--since <ISO time>]");
    return argv.includes("--help") ? 0 : 1;
  }
  const repo = option(argv, "--repo") ?? ghJson(["repo", "view", "--json", "nameWithOwner"]).nameWithOwner;
  console.log(JSON.stringify(collectReviewState({ repo, number, since: option(argv, "--since") }), null, 2));
  return 0;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = main(process.argv.slice(2));
  } catch (error) {
    console.error(`pr-review-state: ${error.message}`);
    process.exitCode = 1;
  }
}
