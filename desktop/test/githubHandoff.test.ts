import { describe, expect, it, vi } from "vitest";

import { readCheckExcerpt, readFailedChecks, readReviewComments } from "../src/main/githubHandoff";

const pr = "https://github.com/acme/widgets/pull/42";
const head = "a".repeat(40);
const jobUrl = "https://github.com/acme/widgets/actions/runs/789/job/123";
const job = { id: 123, name: "Build", head_sha: head, conclusion: "failure", app: { slug: "github-actions" }, details_url: jobUrl };

describe("GitHub delivery handoff", () => {
  it("offers failed Actions jobs for the current PR head", async () => {
    const run = vi.fn()
      .mockResolvedValueOnce(JSON.stringify({ headRefOid: head }))
      .mockResolvedValueOnce(JSON.stringify({ total_count: 107, check_runs: [
        job, { ...job, id: 234, conclusion: "success" }, { ...job, id: 456, head_sha: "b".repeat(40) },
        { ...job, id: 678, app: { slug: "third-party" } },
        { ...job, id: 890, details_url: "https://github.com/acme/other/actions/runs/123/job/890" },
      ] }));
    await expect(readFailedChecks(pr, head, run)).resolves.toEqual({
      items: [{ id: 123, name: "Build", url: jobUrl }], truncated: true,
    });
    expect(run).toHaveBeenNthCalledWith(2, ["api", "repos/acme/widgets/commits/" + head + "/check-runs?per_page=100"]);
  });

  it("reads the selected job's bounded plain-text tail", async () => {
    const run = vi.fn().mockResolvedValueOnce(JSON.stringify(job)).mockResolvedValueOnce(JSON.stringify({ headRefOid: head }));
    const tail = vi.fn().mockResolvedValue("head only\n" + "x".repeat(8_000) + "\r\n\x1b[31mfinal failure\x1b[0m\r\n");
    const result = await readCheckExcerpt(pr, head, 123, run, tail);
    expect(run).toHaveBeenNthCalledWith(1, ["api", "repos/acme/widgets/check-runs/123"]);
    expect(tail).toHaveBeenCalledWith(["run", "view", "789", "--repo", "acme/widgets", "--job", "123", "--log-failed"]);
    expect(result).toMatchObject({ id: 123, name: "Build", url: jobUrl });
    expect(result.text).toHaveLength(6_000);
    expect(result.text.endsWith("\nfinal failure")).toBe(true);
    expect(result.text).not.toContain("head only");
    expect(result.text).not.toContain("\x1b");
  });

  it("rejects wrong checks and PR heads before returning material", async () => {
    const tail = vi.fn().mockResolvedValue("log");
    const wrongJob = vi.fn().mockResolvedValue(JSON.stringify({ ...job, head_sha: "b".repeat(40) }));
    await expect(readCheckExcerpt(pr, head, 123, wrongJob, tail)).rejects.toThrow();
    expect(tail).not.toHaveBeenCalled();
    const movedPr = vi.fn().mockResolvedValueOnce(JSON.stringify(job)).mockResolvedValueOnce(JSON.stringify({ headRefOid: "b".repeat(40) }));
    await expect(readCheckExcerpt(pr, head, 123, movedPr, tail)).rejects.toThrow("커밋이 바뀌었습니다");
    await expect(readFailedChecks("https://example.org/pull/42", head, wrongJob)).rejects.toThrow();
    expect(wrongJob).toHaveBeenCalledTimes(1);
  });

  it("lists the open threads, then what people wrote, with PR links", async () => {
    const summary = { url: pr + "#pullrequestreview-42", author: { __typename: "User", login: "octo" }, body: "Review summary", createdAt: "2026-01-01T00:00:00Z" };
    const inline = { url: pr + "#discussion_r12", body: "x".repeat(6_100) };
    const talk = (id: number, body: string, type = "User") => ({ url: pr + "#issuecomment-" + id, author: { __typename: type, login: "dana" }, body, createdAt: `2026-01-0${id}T00:00:00Z` });
    const run = vi.fn().mockResolvedValue(JSON.stringify({ data: { repository: { pullRequest: {
      headRefOid: head, reviews: { nodes: [summary, { ...summary, url: pr + "#pullrequestreview-24", body: "  " }] },
      comments: { nodes: [talk(2, "<!-- a -->\n<!-- b -->\n### Deep review\n```html\n<!-- keep --><sub>x</sub>\n```\n<!-- end -->"), talk(5, "@dana fix the retry"), talk(3, "@codex review"), talk(4, "Quality Gate passed", "Bot")] },
      reviewThreads: { nodes: [{ path: "src/app.ts", line: 8, isResolved: false, comments: {
        pageInfo: { hasNextPage: true }, nodes: [inline, { ...inline, url: "https://github.com/other/widgets/pull/42#discussion_r15" },
          { url: pr + "#discussion_r13", author: { __typename: "Bot", login: "bot" }, body: "<sub>P2</sub> still open" }],
      } }, { path: "src/done.ts", line: 1, isResolved: true, comments: { nodes: [{ ...inline, url: pr + "#discussion_r14" }] } }] },
    } } } }));
    const result = await readReviewComments(pr, head, run);
    expect(result.truncated).toBe(true);
    expect(result.resolved).toBe(1);
    expect(result.items).toEqual([
      { url: inline.url, author: "", location: "src/app.ts:8", text: "x".repeat(6_000) + "…(생략)\n\n답글 · bot\n<sub>P2</sub> still open" },
      { url: pr + "#issuecomment-5", author: "dana", location: null, text: "@dana fix the retry" },
      { url: pr + "#issuecomment-2", author: "dana", location: null, text: "### Deep review\n```html\n<!-- keep --><sub>x</sub>\n```" },
      { url: summary.url, author: "octo", location: null, text: "Review summary" },
    ]);
  });
});
