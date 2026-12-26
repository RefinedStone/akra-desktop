// 열린 문서 안에서 찾는 막대이다. 문서는 모두 그려져 있으므로 화면의 글에서 찾는다.
import { type RefObject, useEffect, useLayoutEffect, useRef, useState } from "react";

import { Icon } from "../design/icons";
import { findNeedle } from "./find";
import { findRanges, showSideways } from "./findRanges";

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
    CSS.highlights.set(ALL, new Highlight(...ranges.current));
    CSS.highlights.set(CURRENT, range ? new Highlight(range) : new Highlight());
    return range;
  };
  const goTo = (next: number) => {
    const range = mark(next), root = textRef.current;
    if (!root || !range) return;
    const found = range.getBoundingClientRect(), view = root.getBoundingClientRect();
    if (found.top < view.top || found.bottom > view.bottom) root.scrollTop += (found.top - view.top - view.height / 3) / root.currentCSSZoom;
    showSideways(range, root);
  };
  /** 보던 자리에서 가장 가까운 뒤로 간다. 뒤에 없으면 문서의 처음으로 간다. */
  const start = (words: string) => {
    setQuery(words);
    search(words);
    const top = textRef.current?.getBoundingClientRect().top ?? 0;
    goTo(Math.max(0, ranges.current.findIndex((range) => range.getBoundingClientRect().top >= top)));
  };
  const step = (by: 1 | -1) => goTo((at + by + count) % count);

  // 문서를 다시 읽으면 글이 새로 그려진다. 표시만 다시 하고 보던 자리는 그대로 둔다.
  useLayoutEffect(() => {
    search(query);
    mark(Math.max(0, Math.min(at, ranges.current.length - 1)));
  }, [text]);
  useEffect(() => () => { CSS.highlights.delete(ALL); CSS.highlights.delete(CURRENT); }, []);

  return (
    <div className="find-bar document-find" role="search" data-testid="document-find">
      <input autoFocus value={query} placeholder="문서에서 찾기" aria-label="문서에서 찾기" onChange={(event) => start(event.target.value)} data-document-find-input
        onKeyDown={(event) => {
          if (event.key !== "Enter" || event.nativeEvent.isComposing) return;
          event.preventDefault();
          if (count > 0) step(event.shiftKey ? -1 : 1);
        }} />
      <span className="find-count" role="status">{count > 0 ? `${at + 1}/${count}` : query.trim() ? "없음" : ""}</span>
      <button type="button" className="ghost" title="이전 (⇧⏎)" onClick={() => step(-1)} disabled={count === 0}>이전</button>
      <button type="button" className="ghost" title="다음 (⏎)" onClick={() => step(1)} disabled={count === 0}>다음</button>
      <button type="button" className="icon-button" title="닫기 (esc)" onClick={onClose}><Icon name="close" /></button>
    </div>
  );
}
