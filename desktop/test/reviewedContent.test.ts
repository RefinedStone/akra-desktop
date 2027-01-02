// "봤음" 은 사람이 본 내용에 붙는다. 진짜 git 저장소에서 확인한다.
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { readGitFileDiff } from "../src/main/gitFileDiff";
import { reviewedContent } from "../src/renderer/conversation/reviewedContent";

describe("reviewedContent", () => {
  let root: string;
  const git = (...args: string[]) => execFileSync("git", ["-c", "user.name=T", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false", ...args], { cwd: root, windowsHide: true });
  const write = (name: string, text: string) => writeFileSync(join(root, name), text);
  const read = async (name = "a.txt", untracked = false) => reviewedContent(await readGitFileDiff(root, name, untracked, untracked ? "untracked" : "head_worktree"));

  beforeEach(() => {
    root = mkdtempSync(join(tmpdir(), "akra-reviewed-"));
    git("init", "-q");
    write("a.txt", "a\n");
    write("b.txt", "b\n");
    git("add", ".");
    git("commit", "-qm", "first");
    write("a.txt", "a\nmore\n");
    write("b.txt", "b\nmore\n");
  });
  afterEach(() => rmSync(root, { recursive: true, force: true, maxRetries: 5 }));

  it("keeps the mark when the file is staged, another file is committed, or the same text is saved", async () => {
    const seen = await read();
    git("add", "a.txt");
    expect(await read()).toBe(seen);
    git("reset", "-q");
    git("commit", "-qm", "other", "--", "b.txt");
    write("a.txt", "a\nmore\n");
    expect(await read()).toBe(seen);
  });

  it("keeps the mark of a new file when it is staged", async () => {
    write("new.txt", "new\n");
    const seen = await read("new.txt", true);
    git("add", "new.txt");
    expect(await read("new.txt")).toBe(seen);
    git("config", "core.fileMode", "false");
    git("update-index", "--chmod=+x", "new.txt");
    expect(await read("new.txt")).not.toBe(seen);
  });

  it("drops the mark when the text, the mode, or the existence changes", async () => {
    const seen = await read();
    write("a.txt", "a\nless\n");
    const edited = await read();
    write("a.txt", "");
    const emptied = await read();
    rmSync(join(root, "a.txt"));
    const deleted = await read();
    git("checkout", "-q", "--", "a.txt");
    write("a.txt", "a\nmore\n");
    git("update-index", "--chmod=+x", "a.txt");
    git("config", "core.fileMode", "false");
    const executable = await read();
    expect(new Set([seen, edited, emptied, deleted, executable]).size).toBe(5);
  });

  it("stays strict for a file whose text is not read", async () => {
    write("a.txt", "a\0b");
    const seen = await read();
    git("add", "a.txt");
    expect(await read()).not.toBe(seen);
  });
});
