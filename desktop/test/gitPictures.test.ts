import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, expect, it } from "vitest";

import { readGitPictures } from "../src/main/gitPictures";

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
  return { root, git, write: (path: string, bytes: Buffer | string) => writeFileSync(join(root, path), bytes) };
}

it("reads the picture of each side of a comparison", async () => {
  const { root, git, write } = repository();
  for (const name of ["shot.png", "gone.png", "old name.png"]) write(name, png(`${name} 1`));
  write("pointer.png", "version https://git-lfs.github.com/spec/v1\n");
  git("add", ".");
  git("commit", "-q", "-m", "first");
  write("shot.png", png("staged"));
  git("mv", "old name.png", "새 이름.png");
  git("add", ".");
  write("shot.png", png("now"));
  write("새 이름.png", png("moved"));
  rmSync(join(root, "gone.png"));
  write("fresh.png", png("fresh"));

  expect(await readGitPictures(root, "shot.png", null, "head_worktree")).toEqual({ before: url("shot.png 1"), after: url("now") });
  expect(await readGitPictures(root, "shot.png", null, "head_index")).toEqual({ before: url("shot.png 1"), after: url("staged") });
  expect(await readGitPictures(root, "shot.png", null, "index_worktree")).toEqual({ before: url("staged"), after: url("now") });
  expect(await readGitPictures(root, "gone.png", null, "head_worktree")).toEqual({ before: url("gone.png 1"), after: absent });
  expect(await readGitPictures(root, "fresh.png", null, "untracked")).toEqual({ before: absent, after: url("fresh") });
  expect(await readGitPictures(root, "새 이름.png", "old name.png", "head_worktree")).toEqual({ before: url("old name.png 1"), after: url("moved") });
  expect(await readGitPictures(root, "새 이름.png", "old name.png", "index_worktree")).toEqual({ before: url("old name.png 1"), after: url("moved") });
  expect(await readGitPictures(root, "pointer.png", null, "head_worktree")).toEqual({ before: unreadable, after: unreadable });
});

it("refuses a path outside the repository and an unknown comparison", async () => {
  const { root } = repository();
  await expect(readGitPictures(root, "../out.png", null, "head_worktree")).rejects.toThrow();
  await expect(readGitPictures(root, "in.png", "../out.png", "head_worktree")).rejects.toThrow();
  await expect(readGitPictures(root, "in.png", null, "worktree_file")).rejects.toThrow();
});
