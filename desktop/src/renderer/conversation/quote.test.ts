import { describe, expect, it } from "vitest";

import { appendCode, appendQuote, appendTerminalOutput, quoteText, quotedPath } from "./quote";

describe("conversation quote (#2842)", () => {
  it("quotes each line and keeps the existing draft", () => {
    expect(quoteText("first\n\nsecond  \n")).toBe("> first\n>\n> second");
    expect(appendQuote("", "a")).toBe("> a\n\n");
    expect(appendQuote("my note\n", "a\nb")).toBe("my note\n\n> a\n> b\n\n");
  });

  it("puts chosen lines under their place, and only the place when no line is known", () => {
    expect(appendCode("a.txt 1–2:", "diff", "note", "-one\n+two")).toBe("note\n\na.txt 1–2:\n```diff\n-one\n+two\n```\n\n");
    expect(appendCode("a.txt 9–9:", "diff", "", "")).toBe("a.txt 9–9:\n\n");
  });

  it("writes a path from the folder of the conversation, and the whole path outside it", () => {
    expect(quotedPath("C:\\repo", "C:\\repo", "src/a.ts")).toBe("src/a.ts");
    expect(quotedPath("c:/repo/src/", "C:\\repo", "src/a.ts")).toBe("a.ts");
    expect(quotedPath("/repo/src", "/repo", "docs/a.md")).toBe("/repo/docs/a.md");
    expect(quotedPath("/repo", "/other", "a.ts")).toBe("/other/a.ts");
    expect(quotedPath(null, "/repo", "a.ts")).toBe("/repo/a.ts");
  });

  it("puts terminal output in a code block that its own backticks cannot close", () => {
    expect(appendTerminalOutput("", "error: a\n  b  \n\n")).toBe("터미널 출력:\n```\nerror: a\n  b\n```\n\n");
    expect(appendTerminalOutput("왜?\n", "```rs")).toBe("왜?\n\n터미널 출력:\n````\n```rs\n````\n\n");
  });
});
