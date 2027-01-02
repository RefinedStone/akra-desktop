import { mkdir, mkdtemp, realpath, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { expect, it } from "vitest";

import { gitRoots, realFolders } from "../src/main/gitRoots";

it("finds the repository or worktree of each file, and nothing outside this computer", async () => {
  const folder = await mkdtemp(join(await realpath(tmpdir()), "akra-roots-"));
  try {
    await mkdir(join(folder, "app/.git"), { recursive: true });
    await mkdir(join(folder, "app/src"));
    await mkdir(join(folder, "app-fix"));
    await writeFile(join(folder, "app-fix/.git"), "gitdir: ../app/.git/worktrees/app-fix\n");
    // 다른 저장소의 하위 폴더로 가는 링크이다. 파일은 그 저장소에 있다.
    await symlink(join(folder, "app/src"), join(folder, "app-fix/linked"), "junction");
    expect(await gitRoots([join(folder, "app-fix/linked/a.ts"), join(folder, "app-fix/linked/gone/a.ts")])).toEqual([join(folder, "app"), join(folder, "app")]);
    const roots = await gitRoots([
      join(folder, "app/src/a.ts"), join(folder, "app/.git"), join(folder, "app-fix/gone/b.ts"), "src/a.ts", "\\\\server\\share\\a.ts", "//server/share/a.ts",
    ]);
    expect(roots).toEqual([join(folder, "app"), join(folder, "app"), join(folder, "app-fix"), null, null, null]);
    await expect(gitRoots("a")).rejects.toThrow("목록이 아닙니다");
    await expect(gitRoots([1])).rejects.toThrow("목록이 아닙니다");
  } finally {
    await rm(folder, { recursive: true, force: true });
  }
});

it("follows the links of a folder, and gives back a folder it cannot know", async () => {
  const folder = await mkdtemp(join(await realpath(tmpdir()), "akra-real-"));
  try {
    await mkdir(join(folder, "app/src"), { recursive: true });
    await symlink(join(folder, "app"), join(folder, "linked"), "junction");
    const unknown = [join(folder, "gone"), "src", "\\\\server\\share", "//server/share"];
    expect(await realFolders([join(folder, "linked/src"), join(folder, "app"), ...unknown])).toEqual([join(folder, "app/src"), join(folder, "app"), ...unknown]);
    await expect(realFolders("a")).rejects.toThrow("목록이 아닙니다");
  } finally {
    await rm(folder, { recursive: true, force: true });
  }
});
