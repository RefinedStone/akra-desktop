import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { AnswerFilesContext } from "./answerFile";
import { shownBlocks } from "./answerMarkdown";
import { Markdown } from "./Markdown";

const LOCAL = { folder: "C:/work", files: { open: () => undefined, edit: () => undefined, readDocument: async () => "", mediaUrl: async () => "", readImage: async () => "", find: async () => [] } };
const render = (text: string) => renderToStaticMarkup(createElement(Markdown, { text }));

describe("Markdown", () => {
  it("renders code blocks, inline code and GFM tables", () => {
    const html = render("Run `npm test`:\n\n```sh\nnpm test\n```\n\n| a | b |\n| - | - |\n| 1 | 2 |");
    expect(html).toContain("<code>npm test</code>");
    expect(html).toContain('<code class="language-sh">');
    expect(html).toContain("<table>");
  });

  it("closes bold text before a Korean particle, and leaves paths and other languages as they were", () => {
    const bold = (text: string) => render(text).replace('<div class="markdown"><p>', "").replace("</p></div>", "");
    for (const [text, html] of [
      ["답은 **“예”**입니다. **값(기본)**을 쓰고 **30%**가 남습니다.", "답은 <strong>“예”</strong>입니다. <strong>값(기본)</strong>을 쓰고 <strong>30%</strong>가 남습니다."],
      ["**`a.ts`**를 고쳤고 이것은**「끝」**이다", "<strong><code>a.ts</code></strong>를 고쳤고 이것은<strong>「끝」</strong>이다"],
      ["**하나(1)**와 **둘(2)**, ***셋(3)***은", "<strong>하나(1)</strong>와 <strong>둘(2)</strong>, <em><strong>셋(3)</strong></em>은"],
    ]) expect(bold(text!)).toBe(html);
    for (const text of ["src/**와 test/**를 봅니다", "a.*와 b.*를 봅니다", "가 ** 나 ** 다", "가 **나\u3000**다", "가**\u2003나** 다", "값은 **“예입니다", "2 ** 3은 8", 'a **"b"**c']) expect(bold(text)).toBe(text.replaceAll('"', "&quot;"));
    expect(render("| **값(1)**은 |\n| - |")).toContain("<th><strong>값(1)</strong>은</th>");
    expect(shownBlocks("답은 **“예”**입니다")).toEqual(["답은 “예”입니다"]);
  });

  it("opens links in a new window so the app view never navigates", () => {
    const html = render("[docs](https://example.com)");
    expect(html).toContain('href="https://example.com"');
    expect(html).toContain('target="_blank"');
    expect(html).toContain('rel="noreferrer"');
  });

  it("renders a file link as a link only where the file can be opened", () => {
    const link = createElement(Markdown, { text: "[app.ts](/C:/work/app.ts:12) [run](javascript:alert(1)) [mail](mailto:a@example.com)" });
    expect(renderToStaticMarkup(link)).toBe('<div class="markdown"><p><span title="C:/work/app.ts:12" data-file="C:/work/app.ts">app.ts</span> run mail</p></div>');
    const local = renderToStaticMarkup(createElement(AnswerFilesContext.Provider, { value: LOCAL }, link));
    expect(local).toContain('<a href="#" title="C:/work/app.ts:12" data-file="C:/work/app.ts"');
  });

  it("asks for the written issue numbers only, and keeps the text when nothing is known", () => {
    const text = "#4420 과 (#12), PR #7, 색 #000 #123456, acme/app#99, a#33, [#55](https://example.com), `#66`";
    const shown = render(text);
    expect(shown).toContain("<p>#4420 과 (#12), PR #7, 색 #000 #123456, acme/app#99, a#33, <a ");
    // 이 PC 의 대화에서도 저장소를 알기 전에는 글이다.
    expect(renderToStaticMarkup(createElement(AnswerFilesContext.Provider, { value: LOCAL }, createElement(Markdown, { text })))).toBe(shown);
  });

  it("draws only images of this computer, and never loads a web image", () => {
    const local = (text: string) => renderToStaticMarkup(createElement(AnswerFilesContext.Provider, { value: LOCAL }, createElement(Markdown, { text })));
    expect(local("![결과](C:/work/a.png)")).toContain("picture-loading");
    expect(local("![영상](C:/work/a.mp4)")).toContain('data-file="C:/work/a.mp4"');
    expect(local("![웹](https://example.com/a.png)")).toBe('<div class="markdown"><p><a href="https://example.com/a.png" target="_blank" rel="noreferrer">웹</a></p></div>');
    expect(local("[![배지](https://example.com/b.png)](https://example.com)").match(/<a /g)).toHaveLength(1);
    expect(render("![](C:/work/%ED%95%9C%EA%B8%80.png)")).toBe('<div class="markdown"><p><span title="C:/work/한글.png">한글.png</span></p></div>');
  });

  it("does not render raw HTML from the model", () => {
    const html = render('<img src=x onerror="alert(1)"><script>alert(1)</script>');
    expect(html).not.toContain("<img");
    expect(html).not.toContain("<script");
  });
});

it("renders storage evidence as a validated internal action without navigating or interpreting raw commands", () => {
  const html = render("[9 GiB](akra-storage:eyJub2RlIjoiMSJ9)");
  expect(html).toContain("저장 공간에서 보기");
  expect(html).toContain("<button");
  expect(html).not.toContain('href="akra-storage:');
  expect(render("[unsafe](javascript:alert(1))")).not.toContain('href="javascript:');
});

it("renders akra: references as buttons and leaves unknown or malformed ones as plain text", () => {
  const html = render("[the test](akra:review?path=src/lib.rs&line=42) [graph](akra:panel/graph) [c](akra:commit/0123abc) [t](akra:task/task-2) [other](akra:thread/thread-b)");
  expect(html.match(/data-testid="akra-reference-link"/g)).toHaveLength(5);
  for (const label of ["변경 보기 · the test", "패널 열기 · graph", "커밋 보기 · c", "작업 보기 · t", "대화 열기 · other"]) expect(html).toContain(label);
  expect(html).not.toContain('href="akra:');
  for (const text of ["[x](akra:panel/no-such-panel)", "[x](akra:review?path=../etc)", "[x](akra:unknown/1)"]) {
    const plain = render(text);
    expect(plain).toContain(">x<");
    expect(plain).not.toContain("<button");
    expect(plain).not.toContain("<a ");
  }
});
