// 시안 B · 커밋 펼치기: 그래프가 늘 그대로 있고, 누른 커밋이 그 줄 아래에서 펼쳐진다. 브랜치의 차이는 한 줄의 글이다.
import { useState } from "react";

import type { GitGraphRow } from "../../../src/renderer/git/gitGraph";
import { graphWidth, laneColorIndex, laneX } from "../../../src/renderer/git/graphGeometry";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { CommitBody, CommitList, CommitTools, Frame, ListTools, type LoadedRepo, LogView, Notice, PickBar, PlanCard, RepoMenu, Unfinished, useBranch, useRepo } from "../shared";

/** 펼친 자리를 지나가는 선이다. 줄의 아래 경계에 있는 레인을 그대로 잇는다. */
function Through({ row, width }: { row: GitGraphRow; width: number }) {
  return <div className="gv-through" style={{ width }} aria-hidden="true">{[...new Set([...row.lanesThrough, ...row.lanesOut])].map((lane) => <i key={lane} className={`git-lane-${laneColorIndex(lane)}`} style={{ left: laneX(lane) - 1 }} />)}</div>;
}

function Graph({ repo, stage }: { repo: LoadedRepo; stage: string }) {
  const branch = useBranch(repo), { rows } = repo.read.page;
  const [query, setQuery] = useState("");
  const [picks, setPicks] = useState<readonly string[] | null>(null);
  const [selected, setSelected] = useState<string | null>(() => stage === "commit" ? rows.find((row) => row.subject.startsWith("fix(stock)"))!.id : null);
  const [log, setLog] = useState(false);
  if (log) return <LogView repo={repo} onBack={() => setLog(false)} />;
  // 펼친 줄이 없을 때의 계획(stash)은 목록 위에 보인다. 고른 커밋을 필터가 숨겼을 때에도 그렇다.
  const loose = picks === null && !rows.some((row) => row.id === selected);
  return <>
    <div className="gv-line"><span className="gv-grow"><strong>{branch.name ?? "브랜치 없음"}</strong> · 이 브랜치의 커밋 {branch.ahead.size}개 · {branch.base} 의 새 커밋 {branch.behind.size}개</span><RepoMenu repo={repo} onLog={() => setLog(true)} /></div>
    <div className="gv-top"><Unfinished repo={repo} /><Notice repo={repo} />{loose && <PlanCard repo={repo} branch={branch} />}</div>
    <ListTools repo={repo} query={query} setQuery={setQuery} picking={picks !== null} setPicking={(on) => { repo.cancel(); setPicks(on ? [] : null); }} />
    <CommitList repo={repo} branch={branch} selected={selected} query={query} picks={picks} togglePick={(id) => setPicks((now) => now && (now.includes(id) ? now.filter((each) => each !== id) : [...now, id]))}
      onSelect={(id) => { repo.cancel(); setSelected(selected === id ? null : id); }}
      below={(row) => <div className="gv-below" data-testid="gv-below"><span className="gv-gutter" /><Through row={row} width={graphWidth(rows)} />
        <div className="gv-grow"><CommitBody repo={repo} branch={branch} row={row} open={false} /><PlanCard repo={repo} branch={branch} />{repo.asked.phase === "idle" && <CommitTools repo={repo} branch={branch} row={row} />}</div></div>} />
    {picks !== null && <PickBar repo={repo} branch={branch} picks={picks} done={() => { repo.cancel(); setPicks(null); }} />}
  </>;
}

export function GitGraphB({ stage }: VariantProps) {
  const repo = useRepo(stage);
  return <Frame repo={repo}>{(loaded) => <Graph repo={loaded} stage={stage} />}</Frame>;
}
