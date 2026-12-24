// 시안 C · 저장소별 칸: 저장소마다 할 일과 작업 중인 대화를 함께 보인다. 멈춘 일이 많은 저장소가 앞이다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { folderName } from "../../../src/renderer/sidebar/threadStatus";
import { REPOS } from "../core";
import { DemandRow, Follows, groupOf, Head, keyOf, Later, OnFleet, Silent, useBoard } from "../shared";

function RepoBoard({ stage }: { stage: string }) {
  const board = useBoard(stage);
  const repos = REPOS.filter((path) => !board.silent.includes(path)).map((path) => {
    const demands = board.demands.filter((each) => each.repo === path);
    return { path, demands, stopped: demands.filter((each) => groupOf(each) === "stopped").length, follows: board.follows.filter((each) => each.repo === path) };
  }).sort((a, b) => b.stopped - a.stopped || b.demands.length - a.demands.length || b.follows.length - a.follows.length);
  const busy = repos.filter((each) => each.demands.length + each.follows.length > 0), quiet = repos.filter((each) => !busy.includes(each));
  return <div className="c53-page c53-wide" data-testid="c53-c">
    <Head board={board} />
    <Silent board={board} />
    <div className="c53-repos">{busy.map((repo) => <section key={repo.path} className="c53-repo" aria-label={folderName(repo.path)}>
      <h2 title={repo.path}>{folderName(repo.path)}<span className="bar-spacer" />
        {repo.demands.length > 0 && <span className="c53-count">할 일 {repo.demands.length}</span>}</h2>
      {repo.demands.length > 0 && <ul className="c53-list">{repo.demands.map((each) => <DemandRow key={keyOf(each)} demand={each} board={board} repo={false} />)}</ul>}
      <Follows rows={repo.follows} repo={false} />
    </section>)}</div>
    {quiet.length > 0 && <p className="muted">조용한 저장소: {quiet.map((each) => folderName(each.path)).join(", ")}</p>}
    <Later board={board} />
  </div>;
}

export function FleetC({ children, stage }: VariantProps) {
  return <OnFleet board={<RepoBoard stage={stage} />}>{children}</OnFleet>;
}
