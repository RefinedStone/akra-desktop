// 터미널에 찍힌 웹 주소와 파일이다. 보통 글의 주소와 프로그램이 링크로 보낸 주소(OSC 8)를 같은 방법으로 연다.
import type { IBuffer, ILink, ILinkHandler, ILinkProvider, Terminal } from "@xterm/xterm";

import { t } from "../../shared/i18n";
import { MOD_KEY } from "../session/uiStore";

/**
 * 한글처럼 ASCII 가 아닌 글자는 구분 글자 뒤에서만 주소로 본다(`/wiki/문서`, `?q=코틀린`). 영문이나 숫자 뒤에 붙은 것과 조사는
 * 주소를 감싼 글이다(`localhost:3000에서`, `/에서`).
 */
const URL_TEXT = /https?:\/\/(?:[\w!#$%&'()*+,\-./:;=?@[\]~]|(?<=[/=\-_+&?#]|[^\0-\x7f])(?!(?<=[!-~])(?:에서|에|으로|로|을|를|은|는|이|가|와|과|의|도)(?![\p{L}\p{N}]))[^\0-\x7f\P{L}])+/gu; // 번역 안 함: 한국어 조사이다.
/** 빈칸과 따옴표로 나눈 글이다. 이보다 긴 낱말은 경로가 아니다. */
const WORD = /[^\s"'`<>|{},;=]+/g;
const MAX_PATH = 1_024;
/** 도구가 파일과 줄을 적는 꼴이다: `src/a.ts`, `src/a.ts:12:5`, `file:///C:/a.mjs:71`. 그런 파일이 있는지는 모른다. */
const FILE_TEXT = /^(?:file:\/\/(?:\/(?=[A-Za-z]:))?)?((?:[A-Za-z]:(?=[\\/]))?[^:*?]*\.[A-Za-z][A-Za-z0-9]{0,9})(?!\w)(?::([1-9]\d*)(?::\d+)?)?/;
/** 마우스가 지나가기만 한 줄의 파일은 찾지 않는다. 없는 이름은 저장소의 목록을 읽어야 안다. */
const REST_MS = 80;
/** 화면 폭에서 넘친 줄을 위아래로 이만큼만 잇는다. 줄바꿈 없는 큰 출력에서 마우스를 움직일 때마다 전부 읽지 않는다. */
const MAX_ROWS = 100;

/** 짝이 없는 닫는 괄호부터와 끝의 문장 부호는 주소를 감싼 글의 것이다. */
function withoutSentence(text: string): string {
  let round = 0, square = 0, end = 0;
  for (; end < text.length; end += 1) {
    if (text[end] === "(") round += 1;
    else if (text[end] === "[") square += 1;
    else if (text[end] === ")" && --round < 0) break;
    else if (text[end] === "]" && --square < 0) break;
  }
  while (".,:;!?'*([".includes(text[end - 1]!)) end -= 1;
  return text.slice(0, end);
}

type Buffer = Pick<IBuffer, "getLine">;

/** `row`(1부터)를 지나는 줄이다. 화면 폭에서 넘친 줄은 한 줄로 본다. `range` 는 그 글의 칸이고, 이 줄을 지나지 않거나 잘린 글이면 null 이다. */
function lineAt(buffer: Buffer, row: number): { text: string; range(at: number, length: number): ILink["range"] | null } {
  let first = row - 1;
  while (first > 0 && row - first <= MAX_ROWS && buffer.getLine(first)?.isWrapped) first -= 1;
  let text = "";
  /** `text` 의 글자마다 그 칸이다. 넓은 글자는 두 칸이고, 한 칸에 글자가 여럿일 수 있다. */
  const cells: { x: number; last: number; y: number }[] = [];
  let next = first;
  for (; next < row + MAX_ROWS; next += 1) {
    const at = next, line = buffer.getLine(at);
    if (!line || (at > first && !line.isWrapped)) break;
    for (let x = 0; x < line.length; x += 1) {
      const cell = line.getCell(x);
      if (!cell || cell.getWidth() === 0) continue;
      // 두 칸 글자가 마지막 한 칸에 들어가지 못해 다음 줄로 갔다. 그 빈칸은 글이 아니다.
      if (x === line.length - 1 && cell.getChars() === "" && buffer.getLine(at + 1)?.isWrapped && buffer.getLine(at + 1)?.getCell(0)?.getWidth() === 2) continue;
      const chars = cell.getChars() || " ";
      text += chars;
      for (let part = 0; part < chars.length; part += 1) cells.push({ x: x + 1, last: x + cell.getWidth(), y: at + 1 });
    }
  }
  // 한도에서 잘린 줄의 끝에 닿은 주소는 앞이나 뒤가 더 있어서 다른 주소이다.
  const cutBefore = first > 0 && buffer.getLine(first)?.isWrapped, cutAfter = buffer.getLine(next)?.isWrapped;
  const firstSpace = text.search(/\s/), lastSpace = text.search(/\s\S*$/);
  return {
    text,
    range(at, length) {
      const from = cells[at]!, end = cells[at + length - 1]!;
      if (from.y > row || end.y < row || (cutBefore && (firstSpace < 0 || at < firstSpace)) || (cutAfter && at > lastSpace)) return null;
      return { start: { x: from.x, y: from.y }, end: { x: end.last, y: end.y } };
    },
  };
}

/** `row` 를 지나는 주소와 그 칸이다. */
export function urlsAt(buffer: Buffer, row: number): Pick<ILink, "text" | "range">[] {
  const { text, range } = lineAt(buffer, row);
  return [...text.matchAll(URL_TEXT)].flatMap((match) => {
    const url = withoutSentence(text[match.index - 1] === "'" ? match[0].split("'")[0]! : match[0]);
    const at = URL.canParse(url) ? range(match.index, url.length) : null;
    return at ? [{ text: url, range: at }] : [];
  });
}

/** `[slug]/page.tsx` 의 괄호는 경로이고, `(a.ts` 의 괄호는 경로를 감싼 글이다. */
function paired(path: string): boolean {
  let round = 0, square = 0;
  for (const char of path) {
    if (char === "(") round += 1;
    else if (char === "[") square += 1;
    else if ((char === ")" && --round < 0) || (char === "]" && --square < 0)) return false;
  }
  return round === 0 && square === 0;
}

/** 낱말 속의 파일이다. 앞에 붙은 글과 여는 괄호는 뺀다: `(C:\a.mjs:71)`, `Update(src/a.ts)`. */
function fileIn(word: string): { at: number; found: string; path: string; line: string | undefined } | null {
  for (let at = 0; at < word.length;) {
    const [found, path, line] = FILE_TEXT.exec(word.slice(at)) ?? [];
    if (found && path && paired(path)) return { at, found, path, line };
    const next = word.slice(at).search(/[([]/);
    if (next < 0) return null;
    at += next + 1;
  }
  return null;
}

/** `row` 를 지나는 파일의 이름, 줄 번호와 그 칸이다. `tsc` 는 줄을 `a.ts(12,5)` 로 적는다. */
export function filesAt(buffer: Buffer, row: number): (Pick<ILink, "text" | "range"> & { path: string; line: number | null })[] {
  const { text, range } = lineAt(buffer, row);
  return [...text.matchAll(WORD)].flatMap(({ 0: word, index }) => {
    const file = word.length > MAX_PATH ? null : fileIn(word);
    if (!file || /^[\\/]{2}/.test(file.path)) return [];
    const start = index + file.at, end = start + file.found.length;
    const [place = "", placeLine] = file.line ? [] : /^\(([1-9]\d*)(?:,\d+)?\)/.exec(text.slice(end, end + 24)) ?? [];
    const at = range(start, file.found.length + place.length);
    return at ? [{ text: file.found + place, range: at, path: file.path, line: Number(file.line ?? placeLine) || null }] : [];
  });
}

/** 셸이 연 폴더에서 파일을 찾고 연다. */
export interface TerminalFiles {
  find(names: string[]): Promise<(string | null)[]>;
  open(path: string, line: number | null): void;
}

/** Ctrl(macOS 는 ⌘)을 누르고 클릭하면 연다. 그냥 클릭은 터미널을 고르거나 글을 고르는 일이다. 답 속의 링크처럼 기본 브라우저가 연다. */
export function openLinks(terminal: Terminal, container: HTMLElement, files: TerminalFiles): void {
  const wanted = (event: MouseEvent) => event.button === 0 && (MOD_KEY === "⌘" ? event.metaKey : event.ctrlKey);
  const show = (target: string) => { container.title = `${target}\n${t("terminal.openLink", { key: MOD_KEY })}`; };
  const leave = () => { container.removeAttribute("title"); };
  const handler: ILinkHandler = {
    activate: (event, url) => { if (wanted(event)) window.open(url, "_blank"); },
    // 프로그램이 보낸 링크는 보이는 글과 주소가 다를 수 있어서 주소를 먼저 보인다.
    hover: (_event, url) => show(url),
    leave,
  };
  terminal.options.linkHandler = handler;
  terminal.registerLinkProvider({
    provideLinks: (row, found) => found(urlsAt(terminal.buffer.active, row).map((link) => ({
      ...link,
      activate: (event, url) => handler.activate(event, url, link.range),
      hover: (event, url) => handler.hover?.(event, url, link.range),
      leave: (event, url) => handler.leave?.(event, url, link.range),
    }))),
  });
  terminal.registerLinkProvider(fileLinks(terminal, files, { wanted, show, leave }));
}

interface FileLinkActions {
  wanted(event: MouseEvent): boolean;
  show(target: string): void;
  leave(): void;
}

/** 있는 파일만 링크로 준다. 마우스가 머문 줄의 이름을 찾는다. */
export function fileLinks(terminal: { buffer: { active: Buffer } }, files: TerminalFiles, { wanted, show, leave }: FileLinkActions): ILinkProvider {
  let asked = 0;
  return {
    provideLinks: (row, found) => {
      const turn = ++asked;
      const written = filesAt(terminal.buffer.active, row);
      if (written.length === 0) return found(undefined);
      setTimeout(() => {
        if (turn !== asked) return;
        void files.find(written.map(({ path }) => path)).catch(() => []).then((paths) => {
          // 마우스가 다른 줄로 갔다. 늦은 답은 그 줄의 링크를 지운다.
          if (turn !== asked) return;
          // 찾는 동안 이 줄이 다시 찍혔다. 옛 링크는 새 글 위에서 다른 파일을 연다.
          if (JSON.stringify(filesAt(terminal.buffer.active, row)) !== JSON.stringify(written)) return found(undefined);
          found(written.flatMap(({ text, range, line }, index) => {
            const path = paths[index];
            // 같은 이름의 다른 파일일 수 있어서 찾은 파일의 경로를 먼저 보인다.
            return path ? [{ text, range, activate: (event: MouseEvent) => { if (wanted(event)) files.open(path, line); }, hover: () => show(line ? `${path}:${line}` : path), leave }] : [];
          }));
        });
      }, REST_MS);
    },
  };
}
