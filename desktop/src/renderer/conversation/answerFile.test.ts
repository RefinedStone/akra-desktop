import { expect, it } from "vitest";

import { answerFile, documentText, findWrittenFile, folderOf, fullPath, headingIndex, writtenFile } from "./answerFile";

it("reads the file and the line that an answer links to", () => {
  const file = (href: string) => { const read = answerFile(href); return read && `${read.path}|${read.line}`; };
  expect(file("C:/work/app.ts")).toBe("C:/work/app.ts|null");
  expect(file("C:%5Cwork%5Cmy%20app%5C한글.ts:12")).toBe("C:\\work\\my app\\한글.ts|12");
  expect(file("/C:/work/app.ts:12:3")).toBe("C:/work/app.ts|12");
  expect(file("file:///C:/work/app.ts#L7-L9")).toBe("C:/work/app.ts|7");
  expect(file("/home/me/app.ts#L7")).toBe("/home/me/app.ts|7");
  expect(file("src/100%/app.ts:12")).toBe("src/100%/app.ts|12");
  expect(file("docs/a.md#section")).toBe("docs/a.md|null");
});

it("does not read web addresses, other protocols, and network paths as files", () => {
  for (const href of [undefined, "", "#section", "?q=1", "https://example.com/a.ts", "mailto:a@example.com", "javascript:alert(1)", "vscode://file/a", "file://server/share/a.ts",
    "//server/share/a.ts", "\\\\server\\share\\a.ts", "/%5Cserver/share/a.ts", "%5C%5Cserver%5Cshare"]) expect(answerFile(href), String(href)).toBeNull();
});

it("reads a file name written as code, and no other code", () => {
  const file = (code: string) => { const read = writtenFile(code); return read && `${read.path}|${read.line}`; };
  expect(["C:\\work\\my app\\a.ts:12", "/home/me/my app/a.ts:12", "C:\\work\\my app", "C:/work/app/", "/home/me/app"].map(file)).toEqual(["C:\\work\\my app\\a.ts|12", "/home/me/my app/a.ts|12", "C:\\work\\my app|null", "C:/work/app/|null", "/home/me/app|null"]);
  expect(["App.tsx", "src/app.ts:12", "src\\app.ts:12:3", "C:\\work\\a.rs:3-9", "./.github/ci.yml", "(app)/page.tsx"].map(file))
    .toEqual(["App.tsx|null", "src/app.ts|12", "src\\app.ts|12", "C:\\work\\a.rs|3", "./.github/ci.yml|null", "(app)/page.tsx|null"]);
  for (const code of ["npm run test", "src/main/", "Makefile", "1.2.3", "https://example.com/a.ts", "//server/share/a.ts", "\\\\server\\a.ts", "//server/share/app", "/goal", "/", "C:", "/a/b: c", "*.ts", "a.ts:0", ""]) expect(writtenFile(code), code).toBeNull();
});

it("asks for the names of one drawing together, and again when a turn starts or ends", async () => {
  const asked: string[][] = [], there = new Set(["a.ts"]);
  const find = { folder: "/work", files: { find: async (_folder: string, names: string[]) => { asked.push(names); return names.map((name) => there.has(name) ? `/work/${name}` : null); } } };
  const read = (moment: string, ...names: string[]) => Promise.all(names.map((name) => findWrittenFile({ ...find, moment }, name)));
  expect(await read("t1 inProgress", "a.ts", "b.ts", "a.ts")).toEqual(["/work/a.ts", null, "/work/a.ts"]);
  there.add("b.ts");
  there.delete("a.ts");
  expect(await read("t1 inProgress", "a.ts", "b.ts")).toEqual(["/work/a.ts", null]);
  expect(await read("t1 completed", "a.ts", "b.ts")).toEqual([null, "/work/b.ts"]);
  expect(asked).toEqual([["a.ts", "b.ts"], ["a.ts", "b.ts"]]);
});

it("starts the links of a document from its folder, also at the root", () => {
  const next = (document: string) => fullPath(folderOf(document), "next.md");
  expect(["C:/docs/a.md", "C:\\docs\\a.md", "C:/a.md", "/a.md"].map(next)).toEqual(["C:/docs/next.md", "C:/docs/next.md", "C:/next.md", "/next.md"]);
  expect([folderOf("C:/a.md"), folderOf("/a.md")]).toEqual(["C:/", "/"]);
  expect(fullPath("C:/work", "/home/a.md")).toBe("/home/a.md");
  expect([fullPath("C:\\work\\docs\\", "../README.md"), fullPath("/work/docs", "./../docs//a.md"), fullPath("/", "../a.md")]).toEqual(["C:/work/README.md", "/work/docs/a.md", "/a.md"]);
  expect(fullPath("\\\\wsl.localhost\\Ubuntu\\repo\\docs", "../README.md")).toBe("//wsl.localhost/Ubuntu/repo/README.md");
});

it("finds the heading of a link as GitHub does", () => {
  expect(["a.md#%EC%84%A4%EC%B9%98", "a.md#100%", "a.md#L7", "a.md:7#x", "a.md"].map((href) => answerFile(href)?.heading)).toEqual(["설치", "100%", undefined, undefined, undefined]);
  const titles = ["1. 문제 (요약)", "설치", "설치", "`akra_core` / Kernel"];
  expect(["1-문제-요약", "설치", "설치-1", "akra_core--Kernel", "설치-2", "없음"].map((heading) => headingIndex(titles, heading))).toEqual([0, 1, 2, 3, -1, -1]);
  expect(["a", "a-1", "a-2"].map((heading) => headingIndex(["A", "A-1", "A"], heading))).toEqual([0, 1, 2]);
  expect(["a", "a-1", "a-1-1"].map((heading) => headingIndex(["A", "A", "A-1"], heading))).toEqual([0, 1, 2]);
});

it("shows the properties at the start of a document as code", () => {
  expect(documentText("---\r\nstatus: draft\r\n---\r\n# 제목")).toBe("```yaml\nstatus: draft\n```\r\n# 제목");
  for (const text of ["# 제목\n\n---\n\n끝\n\n---\n", "---\n끝이 없는 줄"]) expect(documentText(text)).toBe(text);
});
