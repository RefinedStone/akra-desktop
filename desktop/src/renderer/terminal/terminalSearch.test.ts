import { Terminal } from "@xterm/xterm";
import { describe, expect, it } from "vitest";

import { cellsOf, findInBuffer } from "./terminalSearch";

/** 진짜 xterm 의 버퍼이다. 화면에 붙이지 않아도 글은 읽는다. */
async function printed(text: string, cols = 10): Promise<Terminal> {
  const terminal = new Terminal({ cols, rows: 4, scrollback: 10_000 });
  await new Promise<void>((done) => terminal.write(text, done));
  return terminal;
}
/** 찾은 것마다 줄, 칸, 길이이다. */
const places = (terminal: Terminal, query: string) => findInBuffer(terminal.buffer.active, query)
  .map((found) => [found.row, ...Object.values(cellsOf(terminal.buffer.active, terminal.cols, found))]);

describe("finding a text in the terminal", () => {
  it("reads the lines above the screen, and ignores the case", async () => {
    const terminal = await printed(`FAIL a\r\n${"ok\r\n".repeat(20)}x fail b`);
    expect(places(terminal, "fail")).toEqual([[0, 0, 4], [21, 2, 4]]);
    expect(places(terminal, "nothing")).toEqual([]);
    expect(places(terminal, "  ")).toEqual([]);
  });

  it("goes on over the edge of the screen, and counts a wide letter as two cells", async () => {
    expect(places(await printed("0123456789abcdef"), "89ab")).toEqual([[0, 8, 4]]);
    expect(places(await printed("실패 오류x"), "오류")).toEqual([[0, 5, 4]]);
    expect(places(await printed("가나다라마바사"), "마바")).toEqual([[0, 8, 4]]);
    // 두 줄에 걸친 줄의 둘째 줄에만 있는 글이다.
    expect(places(await printed("0123456789abcdefa"), "cde")).toEqual([[1, 2, 3]]);
  });

  it("skips the empty cell before a wide letter that did not fit", async () => {
    const terminal = await printed("abcd한글", 5);
    expect(places(terminal, "d한")).toEqual([[0, 3, 4]]);
    // 프로그램이 찍은 빈칸은 글이다.
    expect(places(await printed("abcd 한글", 5), "d한")).toEqual([]);
    expect(places(await printed("abcd 한글", 5), "d 한")).toEqual([[0, 3, 4]]);
  });

  it("stays at the right letters behind one that grows in lower case", async () => {
    expect(places(await printed("İ FAIL"), "fail")).toEqual([[0, 2, 4]]);
    expect(places(await printed("İstanbul"), "İST")).toEqual([[0, 0, 3]]);
  });

  it("does not take long on a full scrollback", async () => {
    const terminal = await printed("aaaaaaaaaa".repeat(10_000)), start = performance.now();
    expect(findInBuffer(terminal.buffer.active, "a")).toHaveLength(100_000);
    expect(performance.now() - start).toBeLessThan(2_000);
  });
});
