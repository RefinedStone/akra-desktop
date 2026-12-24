// 시안 B · 목록과 상세: 왼쪽에서 고르고 오른쪽에서 근거를 읽고 정한다. 정하면 다음 일이 바로 나온다.
import { useState, type KeyboardEvent } from "react";

import { attentionCauseText } from "../../../src/renderer/kernel/attentionWords";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { Actions, Failure, FollowSections, GROUPS, groupOf, Grouped, Head, keyOf, Later, OnFleet, RowMenu, Silent, useBoard, Where } from "../shared";

/** 위아래 화살표로 옆 줄에 간다. 포커스가 간 줄이 상세에 나온다. */
function move(event: KeyboardEvent<HTMLElement>) {
  const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
  if (!step) return;
  const rows = [...event.currentTarget.querySelectorAll<HTMLElement>("[data-testid=c53-pick]")];
  rows[rows.indexOf(document.activeElement as HTMLElement) + step]?.focus();
  event.preventDefault();
}

function InboxBoard({ stage }: { stage: string }) {
  const board = useBoard(stage);
  const [picked, setPicked] = useState<string | null>(null);
  const [place, setPlace] = useState(0);
  const flat = GROUPS.flatMap((group) => board.demands.filter((each) => groupOf(each) === group.id));
  // 고른 일이 끝나면 그 자리에 온 다음 일을 보인다.
  const current = flat.find((each) => keyOf(each) === picked) ?? flat[Math.min(place, flat.length - 1)];
  const pick = (key: string) => { setPicked(key); setPlace(flat.findIndex((each) => keyOf(each) === key)); };
  return <div className="c53-split" data-testid="c53-b">
    <div className="c53-left" onKeyDown={move}>
      <Head board={board} />
      <Silent board={board} />
      <Grouped demands={board.demands} render={(demand) => <li data-group={groupOf(demand)}>
        <button type="button" className="c53-pick" data-testid="c53-pick" aria-current={demand === current} onClick={() => pick(keyOf(demand))} onFocus={() => pick(keyOf(demand))}>
          <span className="c53-mark" aria-hidden /><span className="c53-pick-title">{demand.item.summary}</span><Where demand={demand} />
        </button></li>} />
      <Later board={board} />
      <FollowSections follows={board.follows} />
    </div>
    <article className="c53-detail" data-testid="c53-detail">
      {current ? <>
        <p className="c53-detail-top"><Where demand={current} /><span className="bar-spacer" /><RowMenu demand={current} board={board} /></p>
        <h2>{current.item.summary}</h2>
        <p>{attentionCauseText(current.item.cause)}</p>
        {current.command && <><code className="c53-code">$ {current.command.text}</code><p className="muted">{current.command.reason}</p></>}
        {current.failure && <Failure failure={current.failure} open />}
        <div className="c53-actions"><Actions demand={current} /></div>
        {flat.length > 1 && <p className="muted c53-next">다음: {flat[(flat.indexOf(current) + 1) % flat.length]!.item.summary}</p>}
      </> : <p className="muted">정할 것이 없습니다. 새 할 일이 오면 여기에 나옵니다.</p>}
    </article>
  </div>;
}

export function FleetB({ children, stage }: VariantProps) {
  return <OnFleet board={<InboxBoard stage={stage} />}>{children}</OnFleet>;
}
