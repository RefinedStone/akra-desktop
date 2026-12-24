// 시안 C · 창 전체: 설정이 앱 창을 모두 쓴다. 모든 묶음이 한 번에 이어지고 왼쪽 목차가 지금 자리를 따라온다.
import { useEffect, useRef, useState } from "react";

import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { entriesOf, found, GROUPS, Results, SearchField, startAt } from "../shared";

export function SettingsC({ stage, children }: VariantProps) {
  const rows = entriesOf(children);
  const start = startAt(stage);
  const [query, setQuery] = useState(start.query);
  const [now, setNow] = useState(start.group);
  const list = useRef<HTMLDivElement>(null);
  /** 누른 묶음은 끝에 있어서 맨 위까지 못 올라와도 고른 것으로 보인다. */
  const jumped = useRef(false);
  const go = (id: string) => { jumped.current = true; list.current?.querySelector(`[data-group="${id}"]`)?.scrollIntoView({ block: "start" }); setNow(id); };
  useEffect(() => { if (start.group !== "screen") go(start.group); }, [rows.length]);
  const follow = () => {
    if (jumped.current) { jumped.current = false; return; }
    const box = list.current!;
    if (box.scrollTop + box.clientHeight >= box.scrollHeight - 1) return setNow([...box.querySelectorAll<HTMLElement>("[data-group]")].at(-1)?.dataset.group ?? now);
    const top = box.getBoundingClientRect().top + 60;
    const passed = [...box.querySelectorAll<HTMLElement>("[data-group]")].filter((section) => section.getBoundingClientRect().top <= top).at(-1);
    if (passed?.dataset.group) setNow(passed.dataset.group);
  };
  return <div className="c52 c52-split c52-c" data-testid="c52-c">
    <nav aria-label="설정 묶음">
      <SearchField query={query} onChange={setQuery} />
      {GROUPS.map(({ id, name, icon }) => <button key={id} type="button" aria-current={!query && id === now ? "true" : undefined} disabled={!!query} data-testid={`c52-nav-${id}`}
        onClick={() => go(id)}><Icon name={icon} size={14} />{name}</button>)}
    </nav>
    <div className="c52-content" ref={list} onScroll={follow}><Results rows={found(rows, query)} /></div>
  </div>;
}
