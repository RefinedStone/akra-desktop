// 터미널에 찍힌 웹 주소이다. 보통 글의 주소와 프로그램이 링크로 보낸 주소(OSC 8)를 같은 방법으로 연다.
import type { IBuffer, ILink, ILinkHandler, Terminal } from "@xterm/xterm";

import { t } from "../../shared/i18n";
import { MOD_KEY } from "../session/uiStore";

/**
 * 한글처럼 ASCII 가 아닌 글자는 구분 글자 뒤에서만 주소로 본다(`/wiki/문서`, `?q=코틀린`). 영문이나 숫자 뒤에 붙은 것과 조사는
 * 주소를 감싼 글이다(`localhost:3000에서`, `/에서`).
 */
const URL_TEXT = /https?:\/\/(?:[\w!#$%&'()*+,\-./:;=?@[\]~]|(?<=[/=\-_+&?#]|[^\0-\x7f])(?!(?<=[!-~])(?:에서|에|으로|로|을|를|은|는|이|가|와|과|의|도)(?![\p{L}\p{N}]))[^\0-\x7f\P{L}])+/gu; // 번역 안 함: 한국어 조사이다.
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

/** `row`(1부터)를 지나는 주소와 그 칸이다. 화면 폭에서 넘친 줄은 한 줄로 본다. */
export function urlsAt(buffer: Pick<IBuffer, "getLine">, row: number): Pick<ILink, "text" | "range">[] {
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
  return [...text.matchAll(URL_TEXT)]
    .filter((match) => !(cutBefore && !/\s/.test(text.slice(0, match.index))) && !(cutAfter && match.index + match[0].length === text.length))
    .map((match) => ({ at: match.index, url: withoutSentence(text[match.index - 1] === "'" ? match[0].split("'")[0]! : match[0]) }))
    .filter(({ url }) => URL.canParse(url))
    .map(({ at, url }) => ({ text: url, first: cells[at]!, end: cells[at + url.length - 1]! }))
    .map(({ text: url, first: from, end }) => ({ text: url, range: { start: { x: from.x, y: from.y }, end: { x: end.last, y: end.y } } }))
    .filter(({ range }) => range.start.y <= row && row <= range.end.y);
}

/** Ctrl(macOS 는 ⌘)을 누르고 클릭하면 연다. 그냥 클릭은 터미널을 고르거나 글을 고르는 일이다. 답 속의 링크처럼 기본 브라우저가 연다. */
export function openLinks(terminal: Terminal, container: HTMLElement): void {
  const handler: ILinkHandler = {
    activate: (event, url) => {
      if (event.button === 0 && (MOD_KEY === "⌘" ? event.metaKey : event.ctrlKey)) window.open(url, "_blank");
    },
    // 프로그램이 보낸 링크는 보이는 글과 주소가 다를 수 있어서 주소를 먼저 보인다.
    hover: (_event, url) => { container.title = `${url}\n${t("terminal.openLink", { key: MOD_KEY })}`; },
    leave: () => { container.removeAttribute("title"); },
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
}
