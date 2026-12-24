// 시안 A · 할 일 한 목록: 모든 저장소의 할 일을 급한 순서로 한 줄씩 놓는다. 줄에서 바로 끝낸다.
import { useState } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { folderName } from "../../../src/renderer/sidebar/threadStatus";
import { REPOS } from "../core";
import { DemandRow, FollowSections, Grouped, Head, Later, OnFleet, Silent, useBoard } from "../shared";

function ListBoard({ stage }: { stage: string }) {
  const board = useBoard(stage);
  const [repo, setRepo] = useState<string | null>(null);
  const shown = board.demands.filter((each) => repo === null || each.repo === repo);
  const chip = (value: string | null, label: string, count: number) =>
    <button key={label} type="button" className="c53-chip" aria-pressed={repo === value} disabled={count === 0 && value !== null} onClick={() => setRepo(value)}>{label} <span>{count}</span></button>;
  return <div className="c53-page" data-testid="c53-a">
    <Head board={board} />
    {board.demands.length > 0 && <div className="c53-chips" role="group" aria-label="저장소로 거르기">
      {chip(null, "전체", board.demands.length)}
      {REPOS.filter((path) => !board.silent.includes(path)).map((path) => chip(path, folderName(path), board.demands.filter((each) => each.repo === path).length))}
    </div>}
    <Silent board={board} />
    <Grouped demands={shown} render={(demand) => <DemandRow demand={demand} board={board} />} />
    <Later board={board} />
    <FollowSections follows={board.follows.filter((each) => repo === null || each.repo === repo)} />
  </div>;
}

export function FleetA({ children, stage }: VariantProps) {
  return <OnFleet board={<ListBoard stage={stage} />}>{children}</OnFleet>;
}
