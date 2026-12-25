import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, parse } from "node:path";
import { afterAll, beforeAll, expect, it } from "vitest";

import { leadsToNetwork, readAnswerDocument, readAnswerImage, resolveAnswerFile } from "../src/main/answerFile";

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

it("reads only markdown documents of a readable size", async () => {
  await writeFile(join(folder, "보고서.md"), "# 결과");
  await writeFile(join(folder, "big.md"), Buffer.alloc(2_000_001, 32));
  await mkdir(join(folder, "folder.md"));
  expect(await readAnswerDocument(folder, "보고서.md")).toBe("# 결과");
  for (const path of ["big.md", "folder.md", "src/app.ts", "none.md", "//server/share/a.md"]) await expect(readAnswerDocument(folder, path), path).rejects.toThrow();
});

it("reads an image by its content, not by its name", async () => {
  const png = Buffer.from("89504e470d0a1a0a", "hex");
  await writeFile(join(folder, "real.jpg"), png);
  await writeFile(join(folder, "text.png"), "secret");
  await mkdir(join(folder, "folder.png"));
  expect(await readAnswerImage(folder, "real.jpg")).toBe(`data:image/png;base64,${png.toString("base64")}`);
  for (const path of ["text.png", "folder.png", "src/app.ts", "none.png", "//server/share/a.png"]) await expect(readAnswerImage(folder, path), path).rejects.toThrow();
});

it("finds a link to a network folder without following it", async () => {
  const work = join(parse(folder).root, "work"), root = parse(folder).root;
  const links = new Map([[join(work, "logo.png"), "\\\\server\\share\\logo.png"], [join(work, "far"), "near"], [join(work, "near"), "//server/share"],
    [join(work, "local"), join(root, "pictures")], [join(work, "loop"), "loop"], [work, "\\\\nas\\work"]]);
  const read = async (path: string) => links.get(path) ?? Promise.reject(new Error("not a link"));
  for (const path of ["logo.png", "far/a.png", "loop"]) expect(await leadsToNetwork(work, join(work, path), read), path).toBe(true);
  for (const path of ["a.png", "local/a.png"]) expect(await leadsToNetwork(work, join(work, path), read), path).toBe(false);
  // 사용자가 연 작업 폴더 자체는 보지 않는다. 밖에서 시작하면 그 링크도 본다.
  expect(await leadsToNetwork(root, join(work, "a.png"), read)).toBe(true);
});

it("refuses a missing file, a network path, and a relative path without a folder", async () => {
  await expect(resolveAnswerFile(folder, "src/none.ts", null)).rejects.toThrow("없는 파일");
  for (const path of ["//server/share/a.ts", "\\\\server\\share\\a.ts"]) await expect(resolveAnswerFile(folder, path, null)).rejects.toThrow("네트워크");
  // 상대 경로로는 다른 서버에 닿지 못한다.
  await expect(resolveAnswerFile(folder, "../../../../../../../../..//server/share/a.ts", null)).rejects.toThrow("없는 파일");
  await expect(resolveAnswerFile(null, "src/app.ts", null)).rejects.toThrow("작업 폴더");
  await expect(resolveAnswerFile(folder, 3, null)).rejects.toThrow("파일 경로");
});
