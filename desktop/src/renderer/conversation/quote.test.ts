import { describe, expect, it } from "vitest";

import { appendQuote, appendTerminalOutput, quoteText } from "./quote";

describe("conversation quote (#2842)", () => {
  it("quotes each line and keeps the existing draft", () => {
    expect(quoteText("first\n\nsecond  \n")).toBe("> first\n>\n> second");
    expect(appendQuote("", "a")).toBe("> a\n\n");
    expect(appendQuote("my note\n", "a\nb")).toBe("my note\n\n> a\n> b\n\n");
  });

  it("puts terminal output in a code block that its own backticks cannot close", () => {
    expect(appendTerminalOutput("", "error: a\n  b  \n\n")).toBe("터미널 출력:\n```\nerror: a\n  b\n```\n\n");
    expect(appendTerminalOutput("왜?\n", "```rs")).toBe("왜?\n\n터미널 출력:\n````\n```rs\n````\n\n");
  });
});
