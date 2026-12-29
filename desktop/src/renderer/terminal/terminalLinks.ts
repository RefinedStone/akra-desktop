// 터미널에 찍힌 웹 주소이다. 보통 글의 주소와 프로그램이 링크로 보낸 주소(OSC 8)를 같은 방법으로 연다.
import type { IBuffer, ILink, ILinkHandler, Terminal } from "@xterm/xterm";

import { t } from "../../shared/i18n";
import { MOD_KEY } from "../session/uiStore";

/** 주소에 쓰는 ASCII 글자만 받는다: 뒤에 붙은 한국어 조사는 주소가 아니다. */
const URL_TEXT = /https?:\/\/[^\s"'<>`{}|\\^\u0080-\uffff]+/gi;
/** 화면 폭에서 넘친 줄을 위아래로 이만큼만 잇는다. 줄바꿈 없는 큰 출력에서 마우스를 움직일 때마다 전부 읽지 않는다. */
const MAX_ROWS = 20;

/** 짝이 없는 닫는 괄호부터와 끝의 문장 부호는 주소를 감싼 글의 것이다. */
function withoutSentence(text: string): string {
  let round = 0, square = 0, end = 0;
  for (; end < text.length; end += 1) {
    if (text[end] === "(") round += 1;
    else if (text[end] === "[") square += 1;
    else if (text[end] === ")" && --round < 0) break;
    else if (text[end] === "]" && --square < 0) break;
  }
  while (".,:;!?([".includes(text[end - 1]!)) end -= 1;
  return text.slice(0, end);
}

/** `row`(1부터)를 지나는 주소와 그 칸이다. 화면 폭에서 넘친 줄은 한 줄로 본다. */
export function urlsAt(buffer: Pick<IBuffer, "getLine">, row: number): Pick<ILink, "text" | "range">[] {
  let first = row - 1;
  while (first > 0 && row - first <= MAX_ROWS && buffer.getLine(first)?.isWrapped) first -= 1;
  let text = "";
  /** `text` 의 글자마다 그 칸이다. 넓은 글자는 두 칸이고, 한 칸에 글자가 여럿일 수 있다. */
  const cells: { x: number; y: number }[] = [];
  for (let at = first; at < row + MAX_ROWS; at += 1) {
    const line = buffer.getLine(at);
    if (!line || (at > first && !line.isWrapped)) break;
    for (let x = 0; x < line.length; x += 1) {
      const cell = line.getCell(x);
      if (!cell || cell.getWidth() === 0) continue;
      const chars = cell.getChars() || " ";
      text += chars;
      for (let part = 0; part < chars.length; part += 1) cells.push({ x: x + 1, y: at + 1 });
    }
  }
  return [...text.matchAll(URL_TEXT)]
    .map((match) => ({ at: match.index, url: withoutSentence(match[0]) }))
    .filter(({ url }) => URL.canParse(url))
    .map(({ at, url }) => ({ text: url, range: { start: cells[at]!, end: cells[at + url.length - 1]! } }))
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
