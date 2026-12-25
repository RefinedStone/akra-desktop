import { describe, expect, it, vi } from "vitest";

import { failureExcerpt, readCheckExcerpt, readFailedChecks, readReviewComments } from "../src/main/githubHandoff";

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
      items: [{ id: 123, name: "Build", url: jobUrl, cancelled: false }], truncated: true,
    });
    expect(run).toHaveBeenNthCalledWith(2, ["api", "repos/acme/widgets/commits/" + head + "/check-runs?per_page=100"]);
  });

  it("lists the job that was made first above the gate that only collects results", async () => {
    const at = (id: number, name: string, conclusion = "failure") => ({ ...job, id, name, conclusion });
    const run = vi.fn()
      .mockResolvedValueOnce(JSON.stringify({ headRefOid: head }))
      .mockResolvedValueOnce(JSON.stringify({ total_count: 4, check_runs: [at(40, "CI Gate"), at(30, "Rust"), at(20, "macOS", "cancelled"), at(10, "Node")] }));
    const { items } = await readFailedChecks(pr, head, run);
    expect(items.map(({ name, cancelled }) => [name, cancelled])).toEqual([["Node", false], ["macOS", true], ["Rust", false], ["CI Gate", false]]);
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

  // `gh` 가 실패한 단계 대신 작업 전체를 준 모양이다. 진짜 기록의 구조와 같다.
  const logged = (...lines: string[]) => lines.map((line) => `Dev Rust\tUNKNOWN STEP\t2026-12-24T15:39:45.2427766Z ${line}`).join("\n");
  const cleanup = ["##[group]Run actions/upload-artifact@v4", ...Array.from({ length: 80 }, (_, index) => `Uploaded bytes ${index}`), "Post job cleanup.", "Cleaning up orphan processes"];

  it("keeps only the failed step of a log that holds the whole job", () => {
    const step = ["##[group]Run cargo check", "##[endgroup]", "^[[1m^[[91merror[E0432]^[[0m: unresolved import `x`", "##[error]the check failed", "more", "##[error]Process completed with exit code 1."];
    const text = failureExcerpt(logged("##[group]Run actions/checkout@v5", "checked out", ...step, ...cleanup));
    expect(text).toBe(step.join("\n").replace("^[[1m^[[91m", "").replace("^[[0m", ""));
    // 명령이 아닌 단계가 실패하면 그 오류까지이다.
    expect(failureExcerpt(logged("##[group]Run actions/download-artifact@v4", "##[error]Unable to find an artifact", ...cleanup)))
      .toBe("##[group]Run actions/download-artifact@v4\n##[error]Unable to find an artifact");
    // 뒤의 정리 단계도 실패할 수 있다. 처음 실패한 단계가 원인이다.
    expect(failureExcerpt(logged("##[group]Run actions/download-artifact@v4", "##[error]Unable to find an artifact", "##[group]Run ./report.sh", "no report", "##[error]Process completed with exit code 2.", ...cleanup)))
      .toBe("##[group]Run actions/download-artifact@v4\n##[error]Unable to find an artifact");
  });

  it("puts a failed Node test that is far from the end first", () => {
    const passed = Array.from({ length: 900 }, (_, index) => `ok ${index + 2} - passes`);
    const text = failureExcerpt(logged("##[group]Run npm test", "not ok 1 - reads the list", "  ---", "  error: 'expected 1'", "  ...", ...passed, "# fail 1", "##[error]Process completed with exit code 1.", ...cleanup));
    expect(text).toHaveLength(6_000);
    expect(text.startsWith("not ok 1 - reads the list\n  ---\n  error: 'expected 1'\n  ...\n…(생략)\n")).toBe(true);
    expect(text.endsWith("ok 901 - passes\n# fail 1\n##[error]Process completed with exit code 1.")).toBe(true);
    // 실패의 이름은 자른 자리 앞에, 까닭은 뒤에 있어도 함께 남는다.
    for (let filler = 5_880; filler < 6_000; filler += 10) {
      const split = failureExcerpt(logged("##[group]Run npm test", "ok 1 - passes", "not ok 2 - reads the list", "  ---", "  error: 'expected 1'", "  ...", `ok 3 - ${"x".repeat(filler)}`));
      expect(split).toMatch(/not ok 2 - reads the list\n {2}---\n {2}error: 'expected 1'/);
      expect(split.length).toBeLessThanOrEqual(6_000);
    }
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
