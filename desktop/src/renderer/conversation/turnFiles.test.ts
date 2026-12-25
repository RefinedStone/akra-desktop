import { expect, it } from "vitest";

import { turnDiffSources } from "./diff";
import { turnFiles } from "./turnFiles";

const items = (...paths: string[]) => paths.map((path, index) => ({
  type: "fileChange", id: `f${index}`, status: "completed", changes: [{ path, kind: { type: "update", move_path: null }, diff: "@@ -1 +1 @@\n-a\n+b\n" }],
})) as unknown as Parameters<typeof turnDiffSources>[1];
const shown = (cwd: string | null, ...paths: string[]) => {
  const { files, outside } = turnFiles(turnDiffSources(null, items(...paths)), cwd);
  return [outside, ...files.map(({ name, folder, workspacePath, edits }) => `${name}|${folder}|${workspacePath}|${edits.length}`)];
};

it("shows a file that was edited many times once, from the work folder", () => {
  expect(shown("C:\\work\\", "c:/Work/src/a.ts", "C:\\work\\b.md", "c:/Work/src/a.ts", "d/e.ts")).toEqual(["", "a.ts|src|src/a.ts|2", "b.md||b.md|1", "e.ts|d|d/e.ts|1"]);
});

it("knows a file by any spelling of its path", () => {
  expect(shown("C:/work", "C:/work/src/a.ts", "c:\\Work\\src\\A.ts", "src/a.ts", "D:/x/b.ts", "d:\\X\\b.ts")).toEqual(["D:/x", "a.ts|src|src/a.ts|3", "b.ts||null|2"]);
  // Linux 의 파일 이름은 대소문자를 구별한다.
  expect(shown("/work", "/work/a.ts", "a.ts", "/work/A.ts")).toEqual(["", "a.ts||a.ts|2", "A.ts||A.ts|1"]);
});

it("puts the files of another folder last, from the folder that they share", () => {
  expect(shown("/work/app", "/work/app-fix/src/a.ts", "/work/app/b.ts", "/work/app-fix/docs/c.md"))
    .toEqual(["/work/app-fix", "b.ts||b.ts|1", "a.ts|src|null|1", "c.md|docs|null|1"]);
  // 함께 있는 폴더가 없으면 온 경로를 보인다.
  expect(shown("C:/work", "D:/a/b.ts", "E:/c/d.ts")).toEqual(["", "b.ts|D:/a|null|1", "d.ts|E:/c|null|1"]);
  expect(shown(null, "/a/b/c.ts")).toEqual(["/a/b", "c.ts||null|1"]);
});
