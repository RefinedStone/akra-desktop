// 시안 B · 한 줄씩: 지금처럼 목록 하나이다. 설명을 "?" 뒤로 접어 항목이 한 줄이 되고, 위의 단추로 묶음에 바로 간다.
import { useEffect, useRef, useState } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { entriesOf, found, GROUPS, Results, SearchField, startAt } from "../shared";

export function SettingsB({ stage, children }: VariantProps) {
  const rows = entriesOf(children);
  const start = startAt(stage);
  const [query, setQuery] = useState(start.query);
  const list = useRef<HTMLDivElement>(null);
  const go = (id: string) => list.current?.querySelector(`[data-group="${id}"]`)?.scrollIntoView({ block: "start" });
  useEffect(() => { if (start.group !== "screen") go(start.group); }, [rows.length]);
  return <div className="c52 c52-b" data-testid="c52-b">
    <SearchField query={query} onChange={setQuery} />
    <nav aria-label="설정 묶음">{GROUPS.map(({ id, name }) => <button key={id} type="button" data-testid={`c52-nav-${id}`} disabled={!!query} onClick={() => go(id)}>{name}</button>)}</nav>
    <div className="c52-content" ref={list}><Results rows={found(rows, query)} dense /></div>
  </div>;
}
