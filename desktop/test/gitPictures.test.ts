import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, expect, it } from "vitest";

import { readGitFileDiff } from "../src/main/gitFileDiff";
import { readCommitPictures, readGitPictures } from "../src/main/gitPictures";
import type { GitDiffSource } from "../src/shared/bridge";

const folders: string[] = [];
afterEach(() => { for (const folder of folders.splice(0)) rmSync(folder, { recursive: true, force: true, maxRetries: 5 }); });

// 0x80 이 넘는 바이트를 글로 읽으면 깨진다.
const png = (mark: string) => Buffer.concat([Buffer.from("89504e470d0a1a0a00ff80fe", "hex"), Buffer.from(mark)]);
const url = (mark: string) => ({ url: `data:image/png;base64,${png(mark).toString("base64")}` });
const absent = { missing: "absent" }, unreadable = { missing: "unreadable" };

function repository() {
  const root = mkdtempSync(join(tmpdir(), "akra-pictures-"));
  folders.push(root);
  const git = (...args: string[]) => execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "core.autocrlf=false", ...args], { cwd: root, windowsHide: true });
  git("init", "-q");
  const snapshot = async (path: string, source: GitDiffSource = "head_worktree") =>
    (await readGitFileDiff(root, path, source === "untracked", source)).snapshot!.snapshotId;
  return { root, git, snapshot, write: (path: string, bytes: Buffer | string) => writeFileSync(join(root, path), bytes),
    pictures: async (path: string, source?: GitDiffSource) => readGitPictures(root, await snapshot(path, source)) };
}

it("reads the picture of each side of a comparison", async () => {
  const { root, git, write, pictures } = repository();
  for (const name of ["shot.png", "gone.png", "old name.png"]) write(name, png(`${name} 1`));
  write("large.png", "not a picture\0");
  git("add", ".");
  git("commit", "-q", "-m", "first");
  write("shot.png", png("staged"));
  git("mv", "old name.png", "새 이름.png");
  git("add", ".");
  write("shot.png", png("now"));
  write("새 이름.png", png("moved"));
  rmSync(join(root, "gone.png"));
  write("fresh.png", png("fresh"));
  write("large.png", Buffer.concat([png("large"), Buffer.alloc(20_000_000)]));

  expect(await pictures("shot.png")).toEqual({ before: url("shot.png 1"), after: url("now") });
  expect(await pictures("shot.png", "head_index")).toEqual({ before: url("shot.png 1"), after: url("staged") });
  expect(await pictures("shot.png", "index_worktree")).toEqual({ before: url("staged"), after: url("now") });
  expect(await pictures("gone.png")).toEqual({ before: url("gone.png 1"), after: absent });
  expect(await pictures("fresh.png", "untracked")).toEqual({ before: absent, after: url("fresh") });
  expect(await pictures("새 이름.png")).toEqual({ before: url("old name.png 1"), after: url("moved") });
  expect(await pictures("새 이름.png", "index_worktree")).toEqual({ before: url("old name.png 1"), after: url("moved") });
  expect(await pictures("large.png")).toEqual({ before: unreadable, after: unreadable });
});

it("reads the pictures that a commit changed", async () => {
  const { root, git, write } = repository();
  const head = () => git("rev-parse", "HEAD").toString().trim();
  write("old name.png", png("1"));
  git("add", ".");
  git("commit", "-q", "-m", "first");
  const first = head();
  git("mv", "old name.png", "새 이름.png");
  write("새 이름.png", png("2"));
  git("commit", "-q", "-a", "-m", "second");
  write("새 이름.png", png("not committed"));
  expect(await readCommitPictures(root, first, null, "old name.png")).toEqual({ before: absent, after: url("1") });
  expect(await readCommitPictures(root, head(), "old name.png", "새 이름.png")).toEqual({ before: url("1"), after: url("2") });
  await expect(readCommitPictures(root, "--output=x", null, "a.png")).rejects.toThrow();
  await expect(readCommitPictures(root, first, null, "../a.png")).rejects.toThrow();
});

it("keeps a staged deletion apart from a new picture at the same path", async () => {
  const { git, write, pictures } = repository();
  write("shot.png", png("old"));
  git("add", ".");
  git("commit", "-q", "-m", "first");
  git("rm", "-q", "shot.png");
  write("shot.png", png("new"));
  expect(await pictures("shot.png")).toEqual({ before: url("old"), after: absent });
});

it("refuses a diff that is not the state of now, not known, or of another repository", async () => {
  const { root, write, snapshot } = repository();
  write("shot.png", png("one"));
  const read = await snapshot("shot.png", "untracked");
  await expect(readGitPictures(repository().root, read)).rejects.toThrow();
  await expect(readGitPictures(root, "unknown")).rejects.toThrow();
  write("shot.png", png("another"));
  await expect(readGitPictures(root, read)).rejects.toThrow("바뀌었습니다");
});
