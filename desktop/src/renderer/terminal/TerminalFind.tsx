// 터미널 출력에서 찾는 막대이다. 찾은 글은 터미널의 선택으로 보인다. 그래서 바로 복사하거나 대화에 넣을 수 있다.
import type { IMarker, Terminal } from "@xterm/xterm";
import { type RefObject, useEffect, useRef, useState } from "react";

import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { cellsOf, type Found, findInBuffer } from "./terminalSearch";

/** 이 막대가 가리는 줄이다. */
const COVERED_ROWS = 2;

export function TerminalFind({ terminal, field, onClose }: { terminal: Terminal; field: RefObject<HTMLInputElement | null>; onClose(): void }) {
  const [query, setQuery] = useState("");
  const [{ at, count }, setPlace] = useState({ at: 0, count: 0 });
  /** 찾는 글을 고치는 동안에는 이 줄에서 가장 가까운 것을 보인다. */
  const from = useRef(terminal.buffer.active.viewportY);
  /** 지금 보이는 것이다. 새 출력이 줄을 밀어내면 표시가 함께 움직인다. */
  const current = useRef<{ marker: IMarker; at: number } | null>(null);

  // 초점이 이 막대에 있으면 선택은 어두운 회색이다. 색이 많은 로그에서도 찾은 글이 보이게 한다.
  useEffect(() => {
    terminal.options.theme = { selectionInactiveBackground: "#9e6a03" };
    return () => {
      terminal.options.theme = {};
      current.current?.marker.dispose();
    };
  }, [terminal]);

  const show = (all: Found[], next: number) => {
    current.current?.marker.dispose();
    current.current = null;
    setPlace({ at: next, count: all.length });
    const found = all[next], buffer = terminal.buffer.active;
    if (!found) return terminal.clearSelection();
    const { column, length } = cellsOf(buffer, terminal.cols, found);
    terminal.select(column, found.row, length);
    if (found.row < buffer.viewportY + COVERED_ROWS || found.endRow >= buffer.viewportY + terminal.rows) terminal.scrollToLine(Math.max(0, found.row - Math.floor(terminal.rows / 3)));
    current.current = { marker: terminal.registerMarker(found.row - buffer.baseY - buffer.cursorY), at: found.at };
  };
  /** 보던 자리와 그 아래에서 첫째 것이다. 없으면 마지막 것이다: 터미널은 대개 맨 아래를 보고 있다. */
  const nearest = (all: Found[]) => {
    const below = all.findIndex(({ row }) => row >= from.current);
    return below < 0 ? all.length - 1 : below;
  };
  const start = (words: string) => {
    setQuery(words);
    const all = findInBuffer(terminal.buffer.active, words);
    show(all, nearest(all));
  };
  const step = (by: 1 | -1) => {
    const all = findInBuffer(terminal.buffer.active, query), last = current.current;
    const now = last ? all.findIndex((found) => found.row === last.marker.line && found.at === last.at) : -1;
    const next = now < 0 ? nearest(all) : (now + by + all.length) % all.length;
    from.current = all[next]?.row ?? from.current;
    show(all, next);
  };

  return (
    <div className="terminal-find">
      <div className="find-bar" role="search" data-testid="terminal-find"
        onKeyDown={(event) => {
          if (event.nativeEvent.isComposing) return;
          if (event.key === "Escape") onClose();
          else if (event.key === "F3" || (event.key === "Enter" && event.target === field.current)) step(event.shiftKey ? -1 : 1);
          else if (event.code === "KeyF" && (event.metaKey || event.ctrlKey) && !event.altKey) field.current?.select();
          else return;
          event.preventDefault();
          // 앱의 Esc, F3, ⌘F 는 대화의 찾기 막대에 일한다.
          event.stopPropagation();
        }}>
        <input ref={field} autoFocus value={query} placeholder={t("terminal.find")} aria-label={t("terminal.find")} onChange={(event) => start(event.target.value)} />
        <span className="find-count" role="status">{count > 0 ? `${at + 1}/${count}` : query.trim() ? t("conversation.none") : ""}</span>
        <button type="button" className="ghost" title={t("conversation.previousKey")} onClick={() => step(-1)} data-find-step="-1" disabled={count === 0}>{t("conversation.previous")}</button>
        <button type="button" className="ghost" title={t("conversation.nextKey")} onClick={() => step(1)} data-find-step="1" disabled={count === 0}>{t("conversation.next")}</button>
        <button type="button" className="icon-button" title={t("conversation.closeKey")} onClick={onClose}><Icon name="close" /></button>
      </div>
    </div>
  );
}
