import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, beforeAll, expect, it } from "vitest";

import { readAnswerImage, resolveAnswerFile } from "../src/main/answerFile";

let folder: string;
beforeAll(async () => {
  folder = await mkdtemp(join(tmpdir(), "akra-answer-file-"));
  await mkdir(join(folder, "src"));
  for (const name of ["src/app.ts", "setup.exe"]) await writeFile(join(folder, name), "");
});
afterAll(() => rm(folder, { recursive: true, force: true }));

it("opens text in the editor and only shows folders and programs", async () => {
  const target = join(folder, "src", "app.ts");
  expect(await resolveAnswerFile(folder, "src/app.ts", 12)).toEqual({ target, size: 0, editor: true, line: 12 });
  expect(await resolveAnswerFile("", target, -1)).toMatchObject({ target, editor: true, line: undefined });
  expect((await resolveAnswerFile(folder, "src", null)).editor).toBe(false);
  expect((await resolveAnswerFile(folder, "setup.exe", null)).editor).toBe(false);
});

it("reads an image by its content, not by its name", async () => {
  const png = Buffer.from("89504e470d0a1a0a", "hex");
  await writeFile(join(folder, "real.jpg"), png);
  await writeFile(join(folder, "text.png"), "secret");
  await mkdir(join(folder, "folder.png"));
  expect(await readAnswerImage(folder, "real.jpg")).toBe(`data:image/png;base64,${png.toString("base64")}`);
  for (const path of ["text.png", "folder.png", "src/app.ts", "none.png", "//server/share/a.png"]) await expect(readAnswerImage(folder, path), path).rejects.toThrow();
});

it("refuses a missing file, a network path, and a relative path without a folder", async () => {
  await expect(resolveAnswerFile(folder, "src/none.ts", null)).rejects.toThrow("없는 파일");
  for (const path of ["//server/share/a.ts", "\\\\server\\share\\a.ts"]) await expect(resolveAnswerFile(folder, path, null)).rejects.toThrow("네트워크");
  // 상대 경로로는 다른 서버에 닿지 못한다.
  await expect(resolveAnswerFile(folder, "../../../../../../../../..//server/share/a.ts", null)).rejects.toThrow("없는 파일");
  await expect(resolveAnswerFile(null, "src/app.ts", null)).rejects.toThrow("작업 폴더");
  await expect(resolveAnswerFile(folder, 3, null)).rejects.toThrow("파일 경로");
});
