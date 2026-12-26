import { expect, it } from "vitest";

import type { TurnView } from "../conversation/transcript";
import { filesByKind, threadFiles as filesWith, writtenNames } from "./threadFiles";

const turn = (id: string, texts: string[], status: TurnView["status"] = "completed", phase: "commentary" | "final_answer" | null = "final_answer") => ({
  id, status, errorMessage: null, diff: null, plan: null, startedAt: null,
  items: texts.map((text, index) => ({ type: "agentMessage", id: `${id}-${index}`, text, phase, questions: null })),
}) as unknown as TurnView;
const threadFiles = (turns: TurnView[], folder: string) => filesWith(turns, folder, new Map());
const shown = (turns: TurnView[], folder = "C:/work") => threadFiles(turns, folder).map(({ label, place }) => `${label}|${place}`);

it("lists the files of finished answers, the latest first, each once with its last label", () => {
  const turns = [
    turn("1", ["[첫 보고서](<C:/work/a/report.md>) 와 ![그림](shots/one.png)"]),
    turn("2", ["[고친 보고서](/c:/Work/a/report.md) [다른 보고서](C:\\work\\b\\report.md) [**`b.zip`**](b.zip) [폴더](C:/work/out/)"]),
  ];
  expect(shown(turns)).toEqual(["고친 보고서|a/report.md", "다른 보고서|b/report.md", "b.zip|work/b.zip", "폴더|work/out", "그림|shots/one.png"]);
  // Linux 의 파일 이름은 대소문자를 구별한다.
  expect(shown([turn("1", ["[가](/home/A.md) [나](/home/a.md)"])], "/home")).toHaveLength(2);
});

it("knows a file by any spelling of its path, and keeps files that differ", () => {
  const places = (...paths: string[]) => threadFiles(paths.map((path, at) => turn(String(at), [`[가](${path})`])), "/work/app").map(({ place }) => place);
  expect(places("a.md", "./a.md", "out/../a.md", "out//../a.md", ".//a.md", "/work/app/a.md", "/work//app/./a.md", "../app/a.md")).toEqual(["app/a.md"]);
  expect(places("a.md", "../a.md", "out/a.md", "out//b/../c.md", "out/c.md", "/a.md", "/../../b.md"))
    .toEqual(["/b.md", "/a.md", "out/c.md", "out/a.md", "work/a.md", "app/a.md"]);
});

it("reads a link like the answer on the screen", () => {
  const text = `[괄호](out/report(1).md) [제목](out/a.md "설명") [빈칸](out/a%20b.md) [참조][r] [![표지](cover.png)](book.pdf)

| 표 | 파일 |
| --- | --- |
| 가 | [칸](cell.csv) |

[r]: <out/참조 문서.md>`;
  expect(shown([turn("1", [text])])).toEqual(["괄호|out/report(1).md", "제목|out/a.md", "빈칸|out/a b.md", "참조|out/참조 문서.md", "표지|work/book.pdf", "칸|work/cell.csv"]);
});

it("leaves out code places, web links, code blocks, progress notes, and the running turn", () => {
  const text = "[app.ts](C:/work/app.ts:12) [웹](https://example.com/a.md) [앱](akra:panel/docs) `[인라인](a.md)`\n\n```md\n[예](b.md)\n```\n";
  expect(shown([turn("1", [text]), turn("2", ["[중간](c.md)"], "completed", "commentary"), turn("3", ["[쓰는 중](d.md)"], "inProgress")])).toEqual([]);
});

it("lists the documents that Claude named as code, when they are on this PC", () => {
  const turns = [
    turn("1", ["`docs/plan.md` 와 `gone.md` 를 썼습니다. `src/app.ts`, `plan.md:12`, `*.md`, `npm run x.md` 는 문서가 아닙니다.\n\n```\nin-block.md\n```"]),
    turn("2", ["[계획](docs/plan.md) 다음에 `report.html` 을 만들었습니다."]),
    turn("3", ["`later.md` 를 쓰는 중입니다."], "inProgress"),
  ];
  expect(writtenNames(turns)).toEqual(["docs/plan.md", "gone.md", "report.html"]);
  const found = new Map([["docs/plan.md", "docs/plan.md"], ["report.html", "C:/work/out/report.html"]]);
  expect(filesWith(turns, "C:/work", found).map(({ label, place }) => `${label}|${place}`)).toEqual(["계획|docs/plan.md", "report.html|out/report.html"]);
  expect(filesWith(turns, "C:/work", new Map())).toHaveLength(1);
});

it("groups the files by what a person does with them", () => {
  const files = threadFiles([turn("1", ["[a](a.zip) [b](b.png) [c](c.mp4) [d](d.md) [e](e.html)"])], "C:/work");
  expect(filesByKind(files).map((group) => `${group.name} ${group.files.map(({ label }) => label).join("")}`)).toEqual(["문서 de", "영상과 소리 c", "그림 b", "그 밖의 파일 a"]);
});
