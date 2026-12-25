import { expect, it } from "vitest";

import { answerFile } from "./answerFile";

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
