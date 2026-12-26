import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, expect, it } from "vitest";

import { readGitChangedText } from "../src/main/gitChangedText";
import { changedLines, excerpt } from "../src/renderer/conversation/changeSearch";

const folders: string[] = [];
afterEach(() => { for (const folder of folders.splice(0)) rmSync(folder, { recursive: true, force: true, maxRetries: 5 }); });

function repository() {
  const root = mkdtempSync(join(tmpdir(), "akra-change-search-"));
  folders.push(root);
  const git = (...args: string[]) => execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "core.autocrlf=false", ...args], { cwd: root, windowsHide: true, stdio: "pipe" });
  git("init", "-q");
  const write = (path: string, text: string) => writeFileSync(join(root, path), text);
  const places = async (source: "head_worktree" | "head_index" | "index_worktree", cwd = root) =>
    changedLines(await readGitChangedText(cwd, source)).filter(({ text }) => text.includes("needle")).map(({ path, side, line }) => `${side} ${path}:${line}`);
  return { root, git, write, places };
}

it("finds added and removed lines with their line numbers, and nothing in the lines around them", async () => {
  const { root, git, write, places } = repository();
  mkdirSync(join(root, "하위 폴더"));
  write("kept.txt", "needle stays\none\ntwo needle\nthree\n");
  write("gone.txt", "a\nneedle\n");
  write("하위 폴더/old name.txt", "same\nsame 2\nsame 3\nsame 4\n");
  git("add", ".");
  git("commit", "-q", "-m", "first");
  write("kept.txt", "needle stays\none\ntwo\nthree\nneedle\n");
  rmSync(join(root, "gone.txt"));
  git("mv", "하위 폴더/old name.txt", "하위 폴더/new name.txt");
  write("하위 폴더/new name.txt", "same\nsame 2\nsame 3\nsame 4\n++ needle\n");
  write("하위 폴더/created.txt", "x\r\nneedle\r\n");
  const expected = ["old gone.txt:2", "old kept.txt:3", "new kept.txt:5", "new 하위 폴더/new name.txt:5", "new 하위 폴더/created.txt:2"];
  expect(await places("head_worktree")).toEqual(expected);
  // 하위 폴더에서 연 대화도 저장소의 모든 변경을 본다.
  expect(await places("head_worktree", join(root, "하위 폴더"))).toEqual(expected);
});

it("follows the comparison of the panel, also before the first commit", async () => {
  const { git, write, places } = repository();
  write("a.txt", "needle\n");
  git("add", ".");
  write("a.txt", "needle\nsecond needle\n");
  expect(await places("head_index")).toEqual(["new a.txt:1"]);
  expect(await places("index_worktree")).toEqual(["new a.txt:2"]);
  expect(await places("head_worktree")).toEqual(["new a.txt:1", "new a.txt:2"]);
  write("a.txt", "removed again\n");
  expect(await places("head_worktree")).toEqual([]);
  git("commit", "-q", "-m", "first");
  expect(await places("head_worktree")).toEqual(["old a.txt:1"]);
});

it("does not run the programs that the repository sets as filters", async () => {
  const { root, git, write, places } = repository();
  write(".gitattributes", "*.txt filter=fixture\n");
  write("a.txt", "a\n");
  git("add", ".");
  git("commit", "-q", "-m", "first");
  git("config", "filter.fixture.clean", "echo ran > filter-ran; cat");
  write("a.txt", "a\nneedle\n");
  expect(await places("head_worktree")).toEqual(["new a.txt:2"]);
  expect(existsSync(join(root, "filter-ran"))).toBe(false);
  // 이 시험이 필터를 실제로 볼 수 있는지 확인한다.
  git("diff", "HEAD");
  expect(existsSync(join(root, "filter-ran"))).toBe(true);
});

it("says when it read only a part", async () => {
  const { root, git, write } = repository();
  write("a.txt", "a\n");
  git("add", ".");
  git("commit", "-q", "-m", "first");
  write("a.txt", `${"x".repeat(99)}\n`.repeat(50_000));
  write("new.txt", "needle\n");
  expect(await readGitChangedText(root, "head_worktree")).toMatchObject({ truncated: true, created: [] });
});

it("shows the found word of a very long line", () => {
  expect(excerpt("    const Needle = 1;", "needle")).toEqual({ before: "const ", hit: "Needle", after: " = 1;" });
  const { before, hit, after } = excerpt(`${"a".repeat(5_000)}needle${"b".repeat(5_000)}`, "needle");
  expect([before.length, hit, after.length]).toEqual([41, "needle", 160]);
});
