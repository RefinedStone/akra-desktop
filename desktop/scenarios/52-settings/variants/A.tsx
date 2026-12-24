// 시안 A · 목차와 한 묶음: 왼쪽에서 묶음을 고르면 오른쪽에 그 묶음만 있다. 창의 크기가 바뀌지 않는다.
import { useState } from "react";

import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { entriesOf, found, GROUPS, inGroup, Results, SearchField, SettingItem, startAt } from "../shared";

export function SettingsA({ stage, children }: VariantProps) {
  const rows = entriesOf(children);
  const start = startAt(stage);
  const [group, setGroup] = useState(start.group);
  const [query, setQuery] = useState(start.query);
  const now = GROUPS.find(({ id }) => id === group) ?? GROUPS[0]!;
  return <div className="c52 c52-split c52-a" data-testid="c52-a">
    <nav aria-label="설정 묶음">
      <SearchField query={query} onChange={setQuery} />
      {GROUPS.map(({ id, name, icon }) => <button key={id} type="button" aria-current={!query && id === group ? "page" : undefined} data-testid={`c52-nav-${id}`}
        onClick={() => { setGroup(id); setQuery(""); }}><Icon name={icon} size={14} />{name}</button>)}
    </nav>
    <div className="c52-content" key={query ? "search" : group}>
      {query ? <Results rows={found(rows, query)} /> : <section><h3>{now.name}</h3>{inGroup(rows, now).map((row) => <SettingItem key={row.id} row={row} />)}</section>}
    </div>
  </div>;
}
