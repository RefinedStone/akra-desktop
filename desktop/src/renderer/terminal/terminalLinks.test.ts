import { describe, expect, it, vi } from "vitest";

vi.mock("../session/uiStore", () => ({ MOD_KEY: "Ctrl+" }));
import { fileLinks, filesAt, urlsAt } from "./terminalLinks";

/** 줄마다 글이다. `>` 로 시작하면 앞줄에서 넘친 줄이다. 한글은 두 칸이다. `∅` 는 글이 없는 칸이다. */
const screen = (...rows: string[]) => ({
  getLine(at: number) {
    if (rows[at] === undefined) return undefined;
    const cells = [...rows[at]!.replace(/^>/, "")].flatMap((char): [string, number][] => /[가-힣]/.test(char) ? [[char, 2], ["", 0]] : [[char === "∅" ? "" : char, 1]]);
    return {
      isWrapped: rows[at]!.startsWith(">"), length: cells.length, translateToString: () => "",
      getCell: (x: number) => cells[x] && { getChars: () => cells[x]![0], getWidth: () => cells[x]![1] },
    } as never;
  },
});
const texts = (row: number, ...rows: string[]) => urlsAt(screen(...rows), row).map(({ text }) => text);

describe("a web address in the terminal", () => {
  it("ends before the punctuation, the brackets and the Korean text behind it", () => {
    expect(texts(1, "  Local: http://localhost:5173/")).toEqual(["http://localhost:5173/"]);
    expect(texts(1, "(see https://a.dev/x?y=1&z=%20#top).")).toEqual(["https://a.dev/x?y=1&z=%20#top"]);
    expect(texts(1, "http://localhost:3000에서 엽니다, https://b.dev/c!")).toEqual(["http://localhost:3000", "https://b.dev/c"]);
    expect(texts(1, "(https://en.dev/wiki/Function_(mathematics)), [http://[::1]:80/a]")).toEqual(["https://en.dev/wiki/Function_(mathematics)", "http://[::1]:80/a"]);
    expect(texts(1, "http://[::1] https://a.dev/b(. https://... http://[")).toEqual(["http://[::1]", "https://a.dev/b"]);
    expect(texts(1, "https://en.dev/O'Reilly, 'https://a.dev/x','b' fetch('https://b.dev').then **http://c.dev:80**")).toEqual(["https://en.dev/O'Reilly", "https://a.dev/x", "https://b.dev", "http://c.dev:80"]);
    // RFC 3986 이 주소에 허락하는 글자는 모두 남는다.
    expect(texts(1, "https://a.dev/-._~:/?#[]@!$&'()*+,;=%20z")).toEqual(["https://a.dev/-._~:/?#[]@!$&'()*+,;=%20z"]);
    expect(texts(1, "file:///etc/passwd javascript:alert(1) https://")).toEqual([]);
  });

  it("holds Korean letters behind a separator, but not a particle", () => {
    expect(texts(1, "https://ko.dev/wiki/문서_이름 https://a.dev/s?q=코틀린&n=1 https://한국.kr/")).toEqual(["https://ko.dev/wiki/문서_이름", "https://a.dev/s?q=코틀린&n=1", "https://한국.kr/"]);
    expect(texts(1, "https://a.dev/page에서 http://localhost:5173/에서 https://a.dev/도움말")).toEqual(["https://a.dev/page", "http://localhost:5173/", "https://a.dev/도움말"]);
  });

  it("goes on over the edge of the screen, and is found from each of its rows", () => {
    const rows = ["https://a.dev/", ">long/", ">path next", "https://other.dev"];
    for (const row of [1, 2, 3]) expect(urlsAt(screen(...rows), row)).toEqual([{ text: "https://a.dev/long/path", range: { start: { x: 1, y: 1 }, end: { x: 4, y: 3 } } }]);
    expect(texts(4, ...rows)).toEqual(["https://other.dev"]);
  });

  it("counts a wide letter as two cells", () => {
    expect(urlsAt(screen("주소 https://a.dev"), 1)[0]!.range).toEqual({ start: { x: 6, y: 1 }, end: { x: 18, y: 1 } });
  });

  it("is no address when a part of it is too far away to read", () => {
    const long = ["https://a.dev/", ...Array.from({ length: 250 }, () => ">?u=http://b.dev/")];
    expect(texts(1, ...long)).toEqual([]);
    expect(texts(240, ...long)).toEqual([]);
    expect(texts(1, ...long.slice(0, 90))).toHaveLength(1);
  });

  it("goes on when a wide letter did not fit in the last cell", () => {
    const rows = ["https://a.dev/∅", ">문서 끝"];
    for (const row of [1, 2]) expect(urlsAt(screen(...rows), row)).toEqual([{ text: "https://a.dev/문서", range: { start: { x: 1, y: 1 }, end: { x: 4, y: 2 } } }]);
    // 프로그램이 찍은 빈칸은 글이다.
    expect(texts(1, "https://a.dev/ ", ">문서")).toEqual(["https://a.dev/"]);
  });

  it("does not read a huge output without line ends", () => {
    let read = 0;
    const huge = { getLine: (at: number) => { read += 1; return screen(...Array.from({ length: 3 }, () => ">aaaa")).getLine(at % 3); } };
    expect(urlsAt(huge, 5_000)).toEqual([]);
    expect(read).toBeLessThan(1_000);
  });
});

describe("a file in the terminal", () => {
  const files = (text: string) => filesAt(screen(text), 1).map(({ path, line }) => line ? [path, line] : [path]);

  it("is found in the ways that tools write it", () => {
    expect(files("src/a.test.ts:12:const x = 1")).toEqual([["src/a.test.ts", 12]]);
    expect(files("src/a.ts(12,5): error TS2304: Cannot find name 'b.c'.")).toEqual([["src/a.ts", 12], ["b.c"]]);
    expect(files("  --> src\\main.rs:7:9")).toEqual([["src\\main.rs", 7]]);
    expect(files("at run (C:\\dev\\a.mjs:71:17) file:///C:/dev/b.mjs:3 file:///home/c.mjs:4:1")).toEqual([["C:\\dev\\a.mjs", 71], ["C:/dev/b.mjs", 3], ["/home/c.mjs", 4]]);
    expect(files("modified:   문서/읽기.md, a.ts를 고침")).toEqual([["문서/읽기.md"], ["a.ts"]]);
  });

  it("keeps the brackets of a path and drops the ones around it", () => {
    expect(files("src/app/[slug]/page.tsx:12:5 (src/app/(auth)/page.tsx:3) (auth)/page.tsx(7,1)")).toEqual([["src/app/[slug]/page.tsx", 12], ["src/app/(auth)/page.tsx", 3], ["(auth)/page.tsx", 7]]);
    expect(files("Update(src/app/[[...all]]/a.ts) [이름](src/b.ts) [c.ts:4]")).toEqual([["src/app/[[...all]]/a.ts"], ["src/b.ts"], ["c.ts", 4]]);
  });

  it("is no address, version, network path or plain word", () => {
    expect(files("https://a.dev/x.js:80 localhost:3000/a.js v1.2.3 1.2 \\\\host\\share\\a.ts //host/a.ts Makefile 10:20 ... a.")).toEqual([]);
  });

  it("covers the line number, also over the edge of the screen", () => {
    expect(filesAt(screen("in a.ts(12,5)"), 1)[0]).toMatchObject({ text: "a.ts(12,5)", range: { start: { x: 4, y: 1 }, end: { x: 13, y: 1 } } });
    for (const row of [1, 2]) expect(filesAt(screen("x src/lo", ">ng.ts:12 y"), row)).toEqual([{ text: "src/long.ts:12", path: "src/long.ts", line: 12, range: { start: { x: 3, y: 1 }, end: { x: 8, y: 2 } } }]);
  });

  it("is a link only when it exists, and never on a line that was printed again meanwhile", async () => {
    vi.useFakeTimers();
    const terminal = { buffer: { active: screen("a.ts:12 none.ts") } };
    const opened: unknown[] = [];
    const links = fileLinks(terminal, { find: (names) => Promise.resolve(names.map((name) => name === "none.ts" ? null : `/work/${name}`)), open: (...file) => opened.push(file) },
      { wanted: (event) => event.ctrlKey, show: () => undefined, leave: () => undefined });
    const given: (string[] | undefined)[] = [];
    const ask = () => links.provideLinks(1, (found) => {
      given.push(found?.map(({ text }) => text));
      for (const ctrlKey of [false, true]) found?.[0]?.activate({ ctrlKey } as MouseEvent, "");
    });
    ask();
    await vi.advanceTimersByTimeAsync(200);
    expect(given).toEqual([["a.ts:12"]]);
    expect(opened).toEqual([["/work/a.ts", 12]]);
    ask();
    terminal.buffer.active = screen("b.ts:20 none.ts");
    await vi.advanceTimersByTimeAsync(200);
    expect(given).toEqual([["a.ts:12"], undefined]);
    // 마우스가 다른 줄로 간 뒤의 답은 버린다.
    ask();
    ask();
    await vi.advanceTimersByTimeAsync(200);
    expect(given).toEqual([["a.ts:12"], undefined, ["b.ts:20"]]);
    vi.useRealTimers();
  });

  it("does not take long on a long word", () => {
    const start = performance.now();
    expect(files(["a".repeat(40_000), "a.".repeat(20_000), ...Array.from({ length: 20 }, () => "(".repeat(1_000))].join(" "))).toEqual([]);
    expect(performance.now() - start).toBeLessThan(1_000);
  });
});
