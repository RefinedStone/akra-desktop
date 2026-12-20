import assert from "node:assert/strict";
import { test } from "node:test";
import { BODY_LIMIT, collectReviewState, shortBody } from "./pr-review-state.mjs";

/** A fake `gh` that answers by the request it gets. */
function fakeGh(threads) {
  return (args) => {
    const path = args.join(" ");
    if (args[0] === "pr") {
      return { number: 7, url: "u", state: "OPEN", headRefOid: "abc", headRefName: "feat/x", baseRefName: "dev",
        mergeStateStatus: "BLOCKED", mergeable: "MERGEABLE" };
    }
    if (path.includes("/issues/7/comments")) {
      return [[
        { user: { login: "chatgpt-codex-connector[bot]" }, created_at: "2026-12-18T01:00:00Z", html_url: "c1",
          body: "<!-- codex-review-state:v1 {} -->\nCodex Review Summary" },
      ], [
        { user: { login: "RefinedStone" }, created_at: "2026-12-18T00:30:00Z", updated_at: "2026-12-18T03:00:00Z",
          html_url: "c2", body: "**[P2]** deep review" },
      ]];
    }
    if (path.includes("/pulls/7/reviews")) {
      return [[{ user: { login: "bot" }, state: "COMMENTED", submitted_at: "2026-12-18T02:00:00Z", html_url: "r1", body: "" }]];
    }
    if (path.includes("/pulls/7/comments")) {
      return [[{ id: 9, user: { login: "bot" }, path: "a.rs", line: null, original_line: 4, created_at: "2026-12-18T02:00:00Z",
        html_url: "l1", body: "x".repeat(BODY_LIMIT + 5) }]];
    }
    // One thread per page, so a test sees every page read.
    if (args[1] === "graphql") return threads.map((thread) => ({ data: { repository: { pullRequest: { reviewThreads: { nodes: [thread] } } } } }));
    throw new Error(`unexpected gh ${path}`);
  };
}

const threads = [
  { id: "T2", isResolved: true, isOutdated: false, path: "b.rs", line: 1, comments: { nodes: [] } },
  { id: "T1", isResolved: false, isOutdated: false, path: "a.rs", line: 4,
    comments: { nodes: [{ author: { login: "bot" }, body: "fix", url: "t1" }] } },
];

test("collects every author and keeps only unresolved threads", () => {
  const state = collectReviewState({ repo: "o/n", number: 7, gh: fakeGh(threads) });
  assert.deepEqual(state.counts, { conversation: 2, reviews: 1, line_comments: 1, unresolved_threads: 1 });
  assert.deepEqual(state.conversation.map((c) => c.author), ["chatgpt-codex-connector[bot]", "RefinedStone"]);
  assert.equal(state.conversation[0].body, "Codex Review Summary");
  assert.deepEqual(state.unresolved_threads, [{ id: "T1", path: "a.rs", line: 4, outdated: false, author: "bot", url: "t1", body: "fix" }]);
  assert.equal(state.line_comments[0].line, 4);
  assert.equal(state.pr.head, "abc");
});

test("--since keeps items written or edited later; unresolved threads on every page stay", () => {
  const state = collectReviewState({ repo: "o/n", number: 7, since: "2026-12-18T02:30:00Z", gh: fakeGh(threads) });
  assert.deepEqual(state.counts, { conversation: 1, reviews: 0, line_comments: 0, unresolved_threads: 1 });
});

test("--since compares times, so a local offset works, and a bad time is refused", () => {
  const local = collectReviewState({ repo: "o/n", number: 7, since: "2026-12-18T11:30:00+09:00", gh: fakeGh(threads) });
  assert.deepEqual(local.counts, { conversation: 1, reviews: 0, line_comments: 0, unresolved_threads: 1 });
  assert.throws(() => collectReviewState({ repo: "o/n", number: 7, since: "yesterday", gh: fakeGh(threads) }), /not an ISO time/);
});

test("long bodies are cut with their length", () => {
  assert.match(shortBody("y".repeat(BODY_LIMIT + 1)), new RegExp(`… \\(${BODY_LIMIT + 1} characters; open the url\\)$`));
  assert.equal(shortBody(null), "");
});
