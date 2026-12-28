// 열린 문서 안에서 찾는 막대이다. 문서는 모두 그려져 있으므로 화면의 글에서 찾는다.
import { type RefObject, useEffect, useLayoutEffect, useRef, useState } from "react";

import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { findNeedle } from "./find";
import { findRanges, showInside } from "./findRanges";

const ALL = "akra-find-document", CURRENT = "akra-find-document-current";

export function DocumentFind({ textRef, text, onClose }: { textRef: RefObject<HTMLElement | null>; text: string | null; onClose(): void }) {
  const [query, setQuery] = useState("");
  const [{ at, count }, setPlace] = useState({ at: 0, count: 0 });
  const ranges = useRef<Range[]>([]);

  const search = (words: string) => {
    const needle = findNeedle(words);
    ranges.current = textRef.current && needle ? findRanges([textRef.current], needle) : [];
  };
  const mark = (next: number) => {
    const range = ranges.current[next];
    setPlace({ at: next, count: ranges.current.length });
    const all = new Highlight();
    // 큰 문서에서 한 글자를 찾으면 한 번에 넘길 수 있는 인자보다 많다.
    for (const each of ranges.current) all.add(each);
    CSS.highlights.set(ALL, all);
    CSS.highlights.set(CURRENT, range ? new Highlight(range) : new Highlight());
    return range;
  };
  const goTo = (next: number) => {
    const range = mark(next), root = textRef.current;
    if (!root || !range) return;
    const found = range.getBoundingClientRect(), view = root.getBoundingClientRect();
    if (found.top < view.top || found.bottom > view.bottom) root.scrollTop += (found.top - view.top - view.height / 3) / root.currentCSSZoom;
    showInside(range, root);
  };
  /** 보던 자리에서 가장 가까운 뒤로 간다. 뒤에 없으면 문서의 처음으로 간다. */
  const start = (words: string) => {
    setQuery(words);
    search(words);
    const top = textRef.current?.getBoundingClientRect().top ?? 0;
    goTo(Math.max(0, ranges.current.findIndex((range) => range.getBoundingClientRect().top >= top)));
  };
  const step = (by: 1 | -1) => {
    // 파일 이름 링크는 문서보다 늦게 그려져서 앞에서 찾은 자리를 바꾼다.
    search(query);
    const found = ranges.current.length;
    if (found > 0) goTo((at + by + found) % found);
  };

  // 문서를 다시 읽으면 글이 새로 그려진다. 표시만 다시 하고 보던 자리는 그대로 둔다.
  useLayoutEffect(() => {
    search(query);
    mark(Math.max(0, Math.min(at, ranges.current.length - 1)));
  }, [text]);
  useEffect(() => () => { CSS.highlights.delete(ALL); CSS.highlights.delete(CURRENT); }, []);

  return (
    <div className="find-bar document-find" role="search" data-testid="document-find">
      <input autoFocus value={query} placeholder={t("conversation.findInDocument")} aria-label={t("conversation.findInDocument")} onChange={(event) => start(event.target.value)} data-document-find-input
        onKeyDown={(event) => {
          if (event.key !== "Enter" || event.nativeEvent.isComposing) return;
          event.preventDefault();
          step(event.shiftKey ? -1 : 1);
        }} />
      <span className="find-count" role="status">{count > 0 ? `${at + 1}/${count}` : query.trim() ? t("conversation.none") : ""}</span>
      <button type="button" className="ghost" title={t("conversation.previousKey")} onClick={() => step(-1)} data-find-step="-1" disabled={count === 0}>{t("conversation.previous")}</button>
      <button type="button" className="ghost" title={t("conversation.nextKey")} onClick={() => step(1)} data-find-step="1" disabled={count === 0}>{t("conversation.next")}</button>
      <button type="button" className="icon-button" title={t("conversation.closeKey")} onClick={onClose}><Icon name="close" /></button>
    </div>
  );
}
