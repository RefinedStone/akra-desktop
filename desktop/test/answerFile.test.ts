import { execFileSync } from "node:child_process";
import { mkdir, mkdtemp, realpath, rename, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, parse, sep } from "node:path";
import { afterAll, beforeAll, expect, it, vi } from "vitest";

import { answerMediaUrl, serveAnswerMedia } from "../src/main/answerMedia";
import { findAnswerFiles, leadsToNetwork, openablePath, readAnswerDocument, readAnswerImage, resolveAnswerFile } from "../src/main/answerFile";

let folder: string;
beforeAll(async () => {
  folder = await mkdtemp(join(tmpdir(), "akra-answer-file-"));
  await mkdir(join(folder, "src"));
  for (const name of ["src/app.ts", "setup.exe", "run.cmd", "report.html", "Akra.dmg", "start.command"]) await writeFile(join(folder, name), "");
});
afterAll(() => rm(folder, { recursive: true, force: true }));

it("opens text in the editor and only shows folders and programs", async () => {
  const target = join(folder, "src", "app.ts");
  expect(await resolveAnswerFile(folder, "src/app.ts", 12)).toEqual({ target, size: 0, opens: "editor", line: 12 });
  expect(await resolveAnswerFile("", target, -1)).toMatchObject({ target, opens: "editor", line: undefined });
  const opens = async (path: string, line: number | null = null) => (await resolveAnswerFile(folder, path, line)).opens;
  expect(await opens("src")).toBe("file-manager");
  expect(await opens("setup.exe", 3)).toBe("file-manager");
  expect([await opens("run.cmd"), await opens("run.cmd", 3)]).toEqual(["file-manager", "editor"]);
  expect([await opens("Akra.dmg"), await opens("start.command"), await opens("start.command", 3)]).toEqual(["file-manager", "file-manager", "editor"]);
  expect([await opens("report.html"), await opens("report.html", 3)]).toEqual(["browser", "editor"]);
  await mkdir(join(folder, "folder.html"));
  expect(await opens("folder.html")).toBe("file-manager");
});

it("finds a file by the end of its path only when the repository has one such file", async () => {
  const root = await realpath(await mkdtemp(join(tmpdir(), "akra-answer-find-")));
  const git = (...args: string[]) => execFileSync("git", args, { cwd: root });
  try {
    for (const path of ["app/src/main.ts", "app/src/index.ts", "web/src/index.ts", "app/gone.ts", "app/out/built.ts"]) {
      await mkdir(join(root, path, ".."), { recursive: true });
      await writeFile(join(root, path), "");
    }
    await writeFile(join(root, ".gitignore"), "out/\n");
    git("init", "-q");
    git("add", "app/gone.ts", "app/src/main.ts");
    await rm(join(root, "app/gone.ts"));
    const find = (folder: string, ...names: string[]) => findAnswerFiles(folder, names);
    expect(await find(join(root, "app"), "src/index.ts", "main.ts", "src\\main.ts", "./main.ts")).toEqual(["app/src/index.ts", "app/src/main.ts", "app/src/main.ts", "app/src/main.ts"].map((path) => join(root, path)));
    expect(await find(root, "index.ts", "web/src/index.ts", "gone.ts", "built.ts", "ain.ts", "app/src", "../main.ts", "/main.ts", "//server/a.ts", "")).toEqual([null, join(root, "web/src/index.ts"), null, null, null, null, null, null, null, null]);
    expect(await find(join(root, "removed"), "main.ts", join(root, "app/src/main.ts"))).toEqual([null, join(root, "app/src/main.ts")]);
    // 절대 경로는 폴더여도 된다. `src` 같은 말은 폴더의 이름이 아닐 때가 많다.
    expect(await find(join(root, "app"), join(root, "web"), `${root}/web/src/`, join(root, "gone"), "src")).toEqual([join(root, "web", sep), join(root, "web/src", sep), null, null]);
    await mkdir(join(root, "web/notes.md"));
    expect(await find(root, join(root, "web/notes.md"))).toEqual([join(root, "web/notes.md", sep)]);
    // 옮긴 파일의 앞 자리는 스테이지할 때까지 목록에 남는다.
    await rename(join(root, "app/src/main.ts"), join(root, "web/main.ts"));
    expect(await find(root, "main.ts")).toEqual([join(root, "web/main.ts")]);
    // 커밋은 이 저장소에 있을 때만 전체 ID 로 바뀐다. 파일과 섞여도 차례가 그대로이다.
    git("-c", "user.name=Fixture", "-c", "user.email=fixture@localhost.invalid", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "one");
    const [head, tree] = ["HEAD", "HEAD^{tree}"].map((name) => execFileSync("git", ["rev-parse", name], { cwd: root, encoding: "utf8" }).trim());
    expect(await find(root, head!.slice(0, 7), "main.ts", "0000000", tree!.slice(0, 10), head!)).toEqual([head, join(root, "web/main.ts"), null, null, head]);
    expect(await find(join(root, "removed"), head!)).toEqual([null]);
    // 번호는 작업 폴더의 저장소가 GitHub 에 있을 때만 주소가 된다.
    expect(await find(root, "#42")).toEqual([null]);
    git("remote", "add", "origin", "git@github.com:acme/app.git");
    expect(await find(root, "#42", "main.ts", "#0")).toEqual(["https://github.com/acme/app/issues/42", join(root, "web/main.ts"), null]);
    // Git 을 실행하지 못해도 폴더에 있는 파일은 찾는다.
    vi.stubEnv("PATH", "");
    try { expect(await find(root, head!, "web/main.ts", "#42")).toEqual([null, join(root, "web/main.ts"), null]); } finally { vi.unstubAllEnvs(); }
    for (const names of ["a.ts", [1], Array(201).fill("a.ts")]) await expect(findAnswerFiles(root, names)).rejects.toThrow();
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

it.skipIf(process.platform !== "win32")("starts a path on a network folder from that folder", () => {
  const share = "\\\\wsl.localhost\\Ubuntu\\repo";
  expect(openablePath(`${share}\\app`, `${share}\\web\\a.ts`)).toBe("..\\web\\a.ts");
  expect(openablePath("C:\\repo\\app", "C:\\repo\\web\\a.ts")).toBe("C:\\repo\\web\\a.ts");
});

// Windows 는 심볼릭 링크를 만들 때 권한이 필요하다.
it.skipIf(process.platform === "win32")("does not open a script in the browser through a link with a page name", async () => {
  await symlink(join(folder, "start.command"), join(folder, "script.html"));
  await symlink(join(folder, "report.html"), join(folder, "latest.html"));
  expect((await resolveAnswerFile(folder, "script.html", null)).opens).toBe("editor");
  expect((await resolveAnswerFile(folder, "latest.html", null)).opens).toBe("browser");
});

it("reads only markdown documents of a readable size", async () => {
  await writeFile(join(folder, "보고서.md"), "# 결과");
  await writeFile(join(folder, "big.md"), Buffer.alloc(2_000_001, 32));
  await mkdir(join(folder, "folder.md"));
  expect(await readAnswerDocument(folder, "보고서.md")).toBe("# 결과");
  for (const path of ["big.md", "folder.md", "src/app.ts", "none.md", "//server/share/a.md"]) await expect(readAnswerDocument(folder, path), path).rejects.toThrow();
});

it("serves the asked part of a checked video, and nothing else", async () => {
  await writeFile(join(folder, "a.webm"), "0123456789");
  expect((await resolveAnswerFile(folder, "a.webm", null)).opens).toBe("file-manager");
  const url = await answerMediaUrl(folder, "a.webm");
  expect(await answerMediaUrl(folder, "a.webm")).toBe(url);
  const ask = (range?: string, address = url) => serveAnswerMedia(new Request(address, range ? { headers: { range } } : {}));
  const part = await ask("bytes=2-4");
  expect([part.status, part.headers.get("content-range"), await part.text()]).toEqual([206, "bytes 2-4/10", "234"]);
  expect(await (await ask("bytes=7-")).text()).toBe("789");
  const whole = await ask();
  expect([whole.status, await whole.text()]).toEqual([200, "0123456789"]);
  expect((await ask("bytes=10-")).status).toBe(416);
  expect((await ask(undefined, "akra-media://unknown/")).status).toBe(404);
  await rm(join(folder, "a.webm"));
  expect((await ask()).status).toBe(404);
  for (const path of ["src/app.ts", "none.mp4", "//server/share/a.mp4"]) await expect(answerMediaUrl(folder, path), path).rejects.toThrow();
});

// Linux 는 `//tmp` 를 `/tmp` 로 읽는다. 그래서 네트워크 폴더(WSL 등)를 가리키는 작업 폴더를 흉내 낼 수 있다.
it.skipIf(process.platform === "win32")("serves a video of a work folder that is on a network", async () => {
  await writeFile(join(folder, "b.webm"), "0123456789");
  const work = `${folder}-link`;
  await symlink(`/${folder}`, work);
  try {
    const url = await answerMediaUrl(work, "b.webm");
    expect(await (await serveAnswerMedia(new Request(url))).text()).toBe("0123456789");
    await expect(answerMediaUrl(folder, join(work, "b.webm"))).rejects.toThrow("네트워크");
  } finally { await rm(work); }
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
