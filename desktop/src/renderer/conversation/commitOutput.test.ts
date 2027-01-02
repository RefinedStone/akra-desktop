import { describe, expect, it } from "vitest";
import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";
import { turnCommits } from "./commitOutput";

const run = (command: string, aggregatedOutput: string | null, status = "completed") => ({ type: "commandExecution", id: command, command, status, aggregatedOutput }) as unknown as ThreadItem;
const line = (sha: string, subject: string, branch = "feat/x", stat = " 2 files changed, 10 insertions(+), 3 deletions(-)") => `[${branch} ${sha}] ${subject}\n${stat}\n`;

describe("turnCommits", () => {
  it("reads the commits from the output of the commands", () => {
    const output = `lint ok\r\n${line("abc1234", "fix: 합계를 고친다").replaceAll("\n", "\r\n")} create mode 100644 a.ts\r\n${line("def5678", "docs [skip ci]", "detached HEAD", " Date: Sat Dec 26 10:00:00 2026 +0900\n 1 file changed, 1 deletion(-)")}`;
    expect(turnCommits([run("git add -A; git commit -m x", output), run("git commit", line("1111111", "root", "main (root-commit)", " 1 file changed, 0 insertions(+), 0 deletions(-)"), "failed")])).toEqual([
      { sha: "abc1234", branch: "feat/x", subject: "fix: 합계를 고친다", added: 10, removed: 3 },
      { sha: "def5678", branch: "detached HEAD", subject: "docs [skip ci]", added: 0, removed: 1 },
      { sha: "1111111", branch: "main", subject: "root", added: 0, removed: 0 },
    ]);
  });

  it("never drops a commit that it cannot place, and counts each commit once", () => {
    const shas = (...items: ThreadItem[]) => turnCommits(items).map((commit) => commit.sha);
    const first = run("git commit -m a", line("aaaaaaa", "a"));
    expect(shas(first, run("git -C ../other commit --amend --no-edit", line("bbbbbbb", "a")))).toEqual(["aaaaaaa", "bbbbbbb"]);
    expect(shas(first, run("git commit -m b && git commit --amend --no-edit", line("bbbbbbb", "b") + line("ccccccc", "b")))).toEqual(["aaaaaaa", "bbbbbbb", "ccccccc"]);
    expect(shas(first, run("git commit -m b | tee commit.log; cat commit.log", line("bbbbbbb", "b").repeat(2)), first)).toEqual(["aaaaaaa", "bbbbbbb"]);
  });

  it("ignores text that is not a commit", () => {
    const items = [run("cat old.log", line("abc1234", "a")), run("git log", "[main abc1234] talk about it\nno counts here\n"), run("git commit", null), run("git commit", line("abc1234", "a"), "inProgress"), { type: "agentMessage", id: "m", text: line("abc1234", "a") } as unknown as ThreadItem];
    expect(turnCommits(items)).toEqual([]);
    const start = performance.now();
    turnCommits([run("git commit", "[main abc1234] x\n ".repeat(60_000))]);
    expect(performance.now() - start).toBeLessThan(1_000);
  });
});
