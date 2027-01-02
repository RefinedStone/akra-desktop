import { describe, expect, it } from "vitest";

import { activeMention, applyMention, insertPaths, sameMention } from "./fileMention";

describe("file mention (#2837)", () => {
  it("finds the @word before the caret only at a word start", () => {
    expect(activeMention("look at @src/ma", 15)).toEqual({ start: 8, query: "src/ma" });
    expect(activeMention("@", 1)).toEqual({ start: 0, query: "" });
    expect(activeMention("mail me@example.com", 19)).toBeNull();
    expect(activeMention("@done here", 10)).toBeNull();
  });

  it("replaces the @word with the chosen path and keeps the rest", () => {
    const at = activeMention("open @ma now", 8)!;
    expect(applyMention("open @ma now", at, 8, "src/main.ts")).toEqual({ text: "open src/main.ts  now", caret: 17 });
    expect(applyMention("@a", activeMention("@a", 2)!, 2, "my file.txt").text).toBe('"my file.txt" ');
  });

  it("puts dropped files at the caret, relative to the working folder", () => {
    expect(insertPaths("고쳐 주세요", 2, ["/w/app/src/a.ts", "/w/app 2/b.ts", "/etc/hosts"], "/w/app/")).toEqual({
      text: '고쳐 src/a.ts "/w/app 2/b.ts" /etc/hosts  주세요', caret: 39 });
    expect(insertPaths("", 0, ["C:\\Dev\\app\\my file.ts"], "c:/dev/app").text).toBe('"my file.ts" ');
    expect(insertPaths("", 0, ["\\\\server\\share\\a.ts"], "\\\\server\\share").text).toBe("a.ts ");
    expect(insertPaths("", 0, ["/W/app/a.ts", "/w/app", "/w/app\\other"], "/w/app").text).toBe("/W/app/a.ts /w/app /w/app\\other ");
    expect(insertPaths("", 0, ['/w/a "b"\n.ts'], null).text).toBe('"/w/a \\"b\\"\\n.ts" ');
  });

  it("tells when the caret left the open mention", () => {
    const text = "read @main and preserve this instruction";
    const open = activeMention(text, 10);
    expect(sameMention(open, activeMention(text, 10))).toBe(true);
    expect(activeMention(text, text.length)).toBeNull();
    expect(sameMention(open, activeMention(text, text.length))).toBe(false);
    expect(sameMention(open, activeMention(text, 8))).toBe(false);
    expect(sameMention(null, null)).toBe(true);
  });
});
