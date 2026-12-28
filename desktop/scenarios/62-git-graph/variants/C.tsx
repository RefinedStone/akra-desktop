// 시안 C · 브랜치 목록 먼저: 브랜치마다 main 과의 차이를 한 줄로 본다. 브랜치를 누르면 그 브랜치의 커밋만 나온다. 그래프는 둘째 보기이다.
import { useState } from "react";

import { Icon } from "../../../src/renderer/design/icons";
import { type GitGraphRow, type GitRef, relativeTime } from "../../../src/renderer/git/gitGraph";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { compared } from "../core";
import { type Branch, CommitCover, CommitList, Frame, ListTools, type LoadedRepo, LogView, Notice, openThread, PickBar, PlanCard, RepoMenu, Unfinished, useBranch, useRepo } from "../shared";

const local = (ref: GitRef) => ref.kind === "local_branch";

function BranchRow({ repo, branch, item, onOpen }: { repo: LoadedRepo; branch: Branch; item: GitRef; onOpen(): void }) {
  const { page } = repo.read, tip = page.rows.find((row) => row.id === item.target), facts = compared(item.target);
  const tree = page.worktrees.findIndex((each) => local(item) && each.branch === item.name);
  const place = item.name.replace(/^origin\//, "") === branch.base ? "기준 브랜치" : facts.ahead.length === 0 ? `${branch.base} 에 모두 들어 있음` : `커밋 ${facts.ahead.length}개 · ${branch.base} 의 새 커밋 ${facts.behind.length}개`;
  return <li><button type="button" className="gv-branch" onClick={onOpen} data-testid="gv-branch-row">
    <span className="gv-branch-name">{item.head && <span className="git-ref git-ref-current">지금</span>}<strong>{item.name}</strong></span>
    <span className="muted">{tip && relativeTime(tip.authorTime, Date.now())}</span><span className="muted gv-branch-place">{place}</span></button>
    {tree > 0 && <button type="button" className="gv-icon" title="이 브랜치의 스레드 열기" aria-label="이 브랜치의 스레드 열기" onClick={() => openThread(tree)}><Icon name="message" size={13} /></button>}
  </li>;
}

function BranchPage({ repo, branch, item, onBack, onCommit }: { repo: LoadedRepo; branch: Branch; item: GitRef; onBack(): void; onCommit(id: string): void }) {
  const facts = compared(item.target), behind = branch.behind.size;
  const elsewhere = repo.read.page.worktrees.some((tree) => tree.branch === item.name);
  const lines = (title: string, rows: readonly GitGraphRow[]) => rows.length > 0 && <section><h3>{title} {rows.length}</h3><ul>{rows.map((row) => <li key={row.id}><button type="button" className="gv-branch" onClick={() => onCommit(row.id)} data-testid="gv-row"><span className="gv-branch-name">{row.subject}</span><span className="muted">{relativeTime(row.authorTime, Date.now())}</span></button></li>)}</ul></section>;
  return <>
    <div className="gv-cover-head"><button type="button" onClick={() => { repo.cancel(); onBack(); }} data-testid="gv-back">목록</button><strong className="gv-grow">{item.name}</strong></div>
    <div className="gv-scroll gv-branches">{lines("이 브랜치의 커밋", facts.ahead)}{lines(`${branch.base} 의 새 커밋`, facts.behind)}{facts.ahead.length + facts.behind.length === 0 && <p className="muted">{branch.base} 와 같은 자리입니다.</p>}</div>
    <div className="gv-foot"><Notice repo={repo} /><PlanCard repo={repo} branch={branch} />{repo.asked.phase === "idle" && <div className="gv-buttons">
      {item.head && behind > 0 && <><button type="button" className="gv-primary" onClick={() => repo.ask({ kind: "merge", source: branch.baseTip }, `${branch.base} 의 새 커밋 ${behind}개 합치기 (merge)`)}>{branch.base} 합치기</button>
        <button type="button" onClick={() => repo.ask({ kind: "realign", base: branch.baseTip, commits: [...branch.ahead] }, `이 브랜치의 커밋 ${branch.ahead.size}개를 ${branch.base} 위로 옮기기 (rebase)`)}>{branch.base} 위로 옮기기</button></>}
      {!item.head && <button type="button" onClick={() => repo.ask({ kind: "merge", source: item.target }, `지금 브랜치에 합치기 (merge): ${item.name}`)}>지금 브랜치에 합치기</button>}
      {!item.head && local(item) && !elsewhere && <button type="button" onClick={() => repo.ask({ kind: "checkout_branch", branch: item.name }, `체크아웃: ${item.name}`)}>체크아웃</button>}
      {!item.head && elsewhere && <span className="muted">다른 작업 트리가 이 브랜치를 쓰고 있습니다.</span>}</div>}</div>
  </>;
}

function Panel({ repo, stage }: { repo: LoadedRepo; stage: string }) {
  const branch = useBranch(repo), { rows, refs } = repo.read.page;
  const [view, setView] = useState<"branches" | "graph">("branches");
  const [opened, setOpened] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [picks, setPicks] = useState<readonly string[] | null>(null);
  const [selected, setSelected] = useState<string | null>(() => stage === "commit" ? rows.find((row) => row.subject.startsWith("fix(stock)"))!.id : null);
  const [log, setLog] = useState(false);
  const item = refs.find((ref) => `${ref.kind}:${ref.name}` === opened);
  if (log) return <LogView repo={repo} onBack={() => setLog(false)} />;
  const facts = item && compared(item.target);
  if (selected !== null) return <CommitCover repo={repo} branch={branch} rows={facts ? [...facts.ahead, ...facts.behind] : rows} id={selected} onSelect={setSelected} onBack={() => setSelected(null)} />;
  if (item) return <BranchPage repo={repo} branch={branch} item={item} onBack={() => setOpened(null)} onCommit={setSelected} />;
  const byTime = (a: GitRef, b: GitRef) => Number(b.head) - Number(a.head) || (rows.find((row) => row.id === b.target)?.authorTime ?? 0) - (rows.find((row) => row.id === a.target)?.authorTime ?? 0);
  const names = new Set(refs.filter(local).map((ref) => ref.name));
  const group = (title: string, items: readonly GitRef[]) => items.length > 0 && <section><h3>{title} {items.length}</h3><ul>{[...items].sort(byTime).map((ref) => <BranchRow key={ref.name} repo={repo} branch={branch} item={ref} onOpen={() => setOpened(`${ref.kind}:${ref.name}`)} />)}</ul></section>;
  const kept = refs.filter((ref) => ref.kind === "stash" || ref.kind === "backup");
  return <>
    <div className="gv-line"><div className="segmented" role="group" aria-label="보기">{([["branches", "브랜치"], ["graph", "그래프"]] as const).map(([id, label]) => <button key={id} type="button" className={view === id ? "selected" : undefined} aria-pressed={view === id} onClick={() => setView(id)}>{label}</button>)}</div><span className="gv-grow" /><RepoMenu repo={repo} onLog={() => setLog(true)} /></div>
    <div className="gv-top"><Unfinished repo={repo} /><Notice repo={repo} />{picks === null && <PlanCard repo={repo} branch={branch} />}</div>
    {view === "branches" ? <div className="gv-scroll gv-branches">
      {group("이 PC 의 브랜치", refs.filter(local))}
      {group("원격에만 있는 브랜치", refs.filter((ref) => ref.kind === "remote_branch" && !names.has(ref.name.replace(/^origin\//, ""))))}
      {kept.length > 0 && <section><h3>되살릴 수 있는 것 {kept.length}</h3><ul>{kept.map((ref) => { const row = rows.find((each) => each.id === ref.target); return row && <li key={ref.name}><button type="button" className="gv-branch" onClick={() => setSelected(row.id)}><span className="gv-branch-name"><strong>{ref.kind === "stash" ? "치워 둔 변경" : "백업"}</strong> {row.subject}</span><span className="muted">{relativeTime(row.authorTime, Date.now())}</span></button></li>; })}</ul></section>}
    </div> : <>
      <ListTools repo={repo} query={query} setQuery={setQuery} picking={picks !== null} setPicking={(on) => { repo.cancel(); setPicks(on ? [] : null); }} />
      <CommitList repo={repo} branch={branch} selected={null} query={query} picks={picks} togglePick={(id) => setPicks((now) => now && (now.includes(id) ? now.filter((each) => each !== id) : [...now, id]))} onSelect={(id) => { repo.cancel(); setSelected(id); }} />
      {picks !== null && <PickBar repo={repo} branch={branch} picks={picks} done={() => { repo.cancel(); setPicks(null); }} />}
    </>}
  </>;
}

export function GitGraphC({ stage }: VariantProps) {
  const repo = useRepo(stage);
  return <Frame repo={repo}>{(loaded) => <Panel repo={loaded} stage={stage} />}</Frame>;
}
