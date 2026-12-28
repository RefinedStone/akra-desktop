// 시안 A · 내 브랜치 먼저: 지금 브랜치와 main 의 차이, 그리고 main 을 받는 일이 맨 위에 있다. 커밋은 패널 전체에서 본다.
import { useCallback, useState } from "react";

import { Icon } from "../../../src/renderer/design/icons";
import type { GitGraphRow } from "../../../src/renderer/git/gitGraph";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { type Branch, CommitCover, CommitList, Frame, ListTools, type LoadedRepo, LogView, Notice, PickBar, PlanCard, RepoMenu, Unfinished, useBranch, useRepo } from "../shared";

type Scope = "all" | "ahead" | "behind";

function BranchCard({ repo, branch, picking, onLog }: { repo: LoadedRepo; branch: Branch; /** 고르는 동안의 계획은 아래 막대에 있다. */ picking: boolean; onLog(): void }) {
  const { base, baseTip, ahead, behind, unpushed } = branch;
  const mine = [...ahead], unfinished = repo.read.progress.operationInProgress !== null;
  return <section className="gv-card" aria-label="지금 브랜치" data-testid="gv-branch">
    <header><Icon name="branch" size={14} /><strong>{branch.name ?? "브랜치 없음"}</strong><span className="gv-grow" /><RepoMenu repo={repo} onLog={onLog} /></header>
    <p>{branch.name === base ? `${base} 브랜치입니다.` : <>{ahead.size === 0 ? "이 브랜치의 커밋 없음" : `이 브랜치의 커밋 ${ahead.size}개`}{ahead.size > 0 && unpushed !== null && unpushed.size > 0 && ` (push 전 ${unpushed.size}개)`}{ahead.size > 0 && unpushed === null && " (push 한 적 없음)"} · {behind.size === 0 ? `${base} 의 새 커밋 없음` : `${base} 의 새 커밋 ${behind.size}개`}</>}</p>
    <Unfinished repo={repo} />
    <Notice repo={repo} />
    {!picking && <PlanCard repo={repo} branch={branch} />}
    {!unfinished && repo.asked.phase === "idle" && behind.size > 0 && branch.name !== null && branch.name !== base && <div className="gv-buttons">
      <button type="button" className="gv-primary" title="main 의 새 커밋을 병합 커밋으로 받습니다. 이 브랜치의 커밋은 그대로입니다." onClick={() => repo.ask({ kind: "merge", source: baseTip }, `${base} 의 새 커밋 ${behind.size}개 합치기 (merge)`)}>{base} 합치기</button>
      {ahead.size > 0 && <button type="button" title="이 브랜치의 커밋을 main 의 끝에 다시 만듭니다. 커밋의 sha 가 바뀝니다." onClick={() => repo.ask({ kind: "realign", base: baseTip, commits: mine }, `이 브랜치의 커밋 ${ahead.size}개를 ${base} 위로 옮기기 (rebase)`)}>{base} 위로 옮기기</button>}
    </div>}
  </section>;
}

function Graph({ repo, stage }: { repo: LoadedRepo; stage: string }) {
  const branch = useBranch(repo), { rows } = repo.read.page;
  const [scope, setScope] = useState<Scope>("all");
  const [query, setQuery] = useState("");
  const [picks, setPicks] = useState<readonly string[] | null>(null);
  const [selected, setSelected] = useState<string | null>(() => stage === "commit" ? rows.find((row) => row.subject.startsWith("fix(stock)"))!.id : null);
  const [log, setLog] = useState(false);
  const dim = useCallback((row: GitGraphRow) => scope === "ahead" ? !branch.ahead.has(row.id) : scope === "behind" ? !branch.behind.has(row.id) : false, [scope, branch]);
  if (log) return <LogView repo={repo} onBack={() => setLog(false)} />;
  // 범위를 골랐으면 위아래 커밋도 그 범위에서 움직인다.
  if (selected !== null) return <CommitCover repo={repo} branch={branch} rows={rows.filter((row) => !dim(row) || row.id === selected)} id={selected} onSelect={setSelected} onBack={() => setSelected(null)} />;
  return <>
    <BranchCard repo={repo} branch={branch} picking={picks !== null} onLog={() => setLog(true)} />
    <ListTools repo={repo} query={query} setQuery={setQuery} picking={picks !== null} setPicking={(on) => { repo.cancel(); setPicks(on ? [] : null); }} />
    <div className="gv-scopes segmented" role="group" aria-label="보일 커밋">
      {([["all", "모두"], ["ahead", `이 브랜치 ${branch.ahead.size}`], ["behind", `${branch.base} 의 새 커밋 ${branch.behind.size}`]] as const).map(([id, label]) => <button key={id} type="button" className={scope === id ? "selected" : undefined} aria-pressed={scope === id} onClick={() => setScope(id)}>{label}</button>)}
    </div>
    <CommitList repo={repo} branch={branch} short selected={null} query={query} dim={dim} picks={picks} togglePick={(id) => setPicks((now) => now && (now.includes(id) ? now.filter((each) => each !== id) : [...now, id]))}
      onSelect={(id) => { repo.cancel(); setSelected(id); }} />
    {picks !== null && <PickBar repo={repo} branch={branch} picks={picks} done={() => { repo.cancel(); setPicks(null); }} />}
  </>;
}

export function GitGraphA({ stage }: VariantProps) {
  const repo = useRepo(stage);
  return <Frame repo={repo}>{(loaded) => <Graph repo={loaded} stage={stage} />}</Frame>;
}
