// plan 62 의 시안들이 같이 쓰는 것이다. 값은 `core.ts` 에서만 읽고, 줄의 선, 계획의 글, diff 는 제품의 것을 쓴다.
import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";

import { copyText } from "../../src/renderer/conversation/copyText";
import { parseGitDiff } from "../../src/renderer/conversation/diff";
import { DiffFileList } from "../../src/renderer/conversation/DiffView";
import { Icon } from "../../src/renderer/design/icons";
import { MenuItem, PopMenu } from "../../src/renderer/design/PopMenu";
import { BranchCleanup } from "../../src/renderer/git/BranchCleanup";
import { type BadgeFolder, commitDetailFrom, findRows, type GitGraphRow, type GitRef, type GitRefLabel, type GitThreadBadge, graphPageFrom, refLabels, relativeTime, shortSha, threadBadges } from "../../src/renderer/git/gitGraph";
import { blockerText, commitActions, type GitOperation, type GitOperationPlan, type GitOperationRecord, noticeFrom, outcomeFrom, planFrom, planSummary, recordFrom, recordStatus, recordTitle } from "../../src/renderer/git/gitOperations";
import { graphWidth, laneColorIndex, laneX, NODE_RADIUS, ROW_HEIGHT, rowPaths } from "../../src/renderer/git/graphGeometry";
import { ALL_HISTORY, type GraphFilter, filterSummary } from "../../src/renderer/git/graphView";
import { GraphFilters } from "../../src/renderer/git/GraphFilters";
import { openPanel } from "../../src/renderer/session/uiStore";
import { answer, compared, ownSince, WORKSPACE } from "./core";
import "./gitGraph.css";

const FOLDERS: BadgeFolder[] = [
  { cwd: WORKSPACE, threads: [{ id: "thr_stock", title: "재고가 음수가 되는 주문", updatedAt: 2 }] },
  { cwd: `${WORKSPACE}-page`, threads: [{ id: "thr_page", title: "주문 목록의 두 번째 쪽", updatedAt: 1 }] },
];
export const openThread = (index: number) => document.querySelectorAll<HTMLElement>('[data-testid="thread-entry"]')[index]?.click();
/** `origin/main` 을 `main` 으로 부른다. */
export const plainBase = (base: string) => base.replace(/^origin\//, "");

/**
 * stash 는 커밋 둘로 되어 있다. index 를 담은 둘째 커밋은 사람에게 뜻이 없으므로 줄에서 뺀다. 시안에서는 화면이 한다.
 * 제품에서는 Gateway 가 빼고 레인을 정한다 (core 범위).
 */
function foldStashes(rows: readonly GitGraphRow[], refs: readonly GitRef[]): GitGraphRow[] {
  const stashes = new Set(refs.filter((ref) => ref.kind === "stash").map((ref) => ref.target));
  const hidden = new Map(rows.filter((row) => stashes.has(row.id)).flatMap((row) => row.parents.slice(1).map((parent) => [parent, row.id] as const)));
  const lanes = new Map(rows.filter((row) => hidden.has(row.id)).map((row) => [hidden.get(row.id)!, row.lane]));
  return rows.filter((row) => !hidden.has(row.id)).map((row) => {
    const gone = lanes.get(row.id);
    const subject = stashes.has(row.id) ? row.subject.replace(/^WIP on ([^:]+):.*$/, "$1 에서") : row.subject;
    return gone === undefined ? row : { ...row, subject, lanesOut: row.lanesOut.filter((lane) => lane !== gone) };
  });
}

type Phase = { phase: "idle" } | { phase: "planned"; title: string; plan: GitOperationPlan };

export function useRepo(stage: string) {
  const [version, setVersion] = useState(0);
  const [filter, setFilter] = useState<GraphFilter>(ALL_HISTORY);
  const [asked, setAsked] = useState<Phase>({ phase: "idle" });
  const [notice, setNotice] = useState<ReturnType<typeof noticeFrom> | null>(null);
  const call = (method: string, params: object = {}): unknown => {
    const answered = answer(method, { cwd: WORKSPACE, ...params }, stage)!;
    if ("error" in answered) throw new Error(answered.error.message);
    return answered.result;
  };
  const read = useMemo(() => {
    try {
      const page = graphPageFrom(call("akra/git/graph", filter === ALL_HISTORY ? {} : { filter }));
      const progress = call("akra/git/refs") as { operationInProgress: string | null; conflictedFiles: number };
      const records = (call("akra/git/operations") as { operations: unknown[] }).operations.flatMap((entry) => recordFrom(entry) ?? []);
      return { ok: true as const, page: { ...page, rows: foldStashes(page.rows, page.refs) }, progress, records };
    } catch (error) {
      return { ok: false as const, message: (error as Error).message };
    }
  }, [version, filter, stage]);
  const reload = () => setVersion((now) => now + 1);
  const finish = (result: unknown, undo = false) => { setNotice(noticeFrom(outcomeFrom(result), undo)); setAsked({ phase: "idle" }); reload(); };
  return {
    read, reload, filter, setFilter, asked, notice, dismiss: () => setNotice(null),
    /** 계획을 읽는다. 실행은 사람이 계획을 보고 누른다. */
    ask: (operation: GitOperation, title: string) => { setNotice(null); setAsked({ phase: "planned", title, plan: planFrom(call("akra/git/plan", { operation })) }); },
    cancel: () => setAsked({ phase: "idle" }),
    run: (plan: GitOperationPlan) => finish(call("akra/git/execute", { operation: plan.operation, expectation: plan.expectation })),
    undo: (opId: string) => finish(call("akra/git/undo", { opId }), true),
    resolve: (opId: string, action: "continue" | "skip" | "abort") => { try { finish(call("akra/git/resolvePick", { opId, action })); } catch (error) { setNotice({ text: (error as Error).message, failed: true, record: null }); } },
    detail: (commit: string) => commitDetailFrom(call("akra/git/commit", { commit })),
  };
}
export type Repo = ReturnType<typeof useRepo>;
export type LoadedRepo = Repo & { read: { ok: true } };

/** 지금 브랜치에 대해 아는 것이다. */
export function useBranch(repo: LoadedRepo) {
  const { page } = repo.read;
  return useMemo(() => {
    const name = page.refs.find((ref) => ref.head)?.name ?? null;
    const facts = compared();
    return {
      name, base: plainBase(facts.base), baseTip: facts.baseTip,
      ahead: new Set(facts.ahead.map((row) => row.id)), behind: new Set(facts.behind.map((row) => row.id)),
      /** 원격에 없는 커밋이다. 원격 브랜치가 없으면 null 이다. */
      unpushed: facts.unpushed && new Set(facts.unpushed),
    };
  }, [page]);
}
export type Branch = ReturnType<typeof useBranch>;

/** 계획의 글이다. 내 커밋을 다시 적용하는 작업은 "빠진다" 고 하지 않는다: 뒤에 다시 들어온다. */
function planLines(plan: GitOperationPlan, branch: Branch): string[] {
  if (plan.operation.kind !== "realign") return planSummary(plan);
  const rewritten = branch.unpushed === null ? 0 : [...branch.ahead].filter((id) => !branch.unpushed!.has(id)).length;
  const trouble = (plan.pickLines ?? []).filter((line) => !line.endsWith("적용 가능"));
  return [
    `이 브랜치의 커밋 ${plan.operation.commits.length}개를 ${plan.operation.base === branch.baseTip ? `${branch.base} 의 끝` : shortSha(plan.operation.base)} 위에 다시 만듭니다.`,
    ...(trouble.length > 0 ? trouble : ["충돌 없이 적용할 수 있습니다."]),
    ...(rewritten > 0 ? [`이미 push 한 커밋 ${rewritten}개의 sha 가 바뀝니다. 다음 push 는 원격을 덮어써야 합니다.`] : []),
    "지금 자리는 백업에 남습니다. 끝난 뒤에 되돌릴 수 있습니다.",
  ];
}

export function PlanCard({ repo, branch }: { repo: Repo; branch: Branch }) {
  const { asked } = repo;
  const card = useRef<HTMLElement>(null);
  useEffect(() => { if (asked.phase === "planned") card.current?.scrollIntoView({ block: "nearest" }); }, [asked]);
  if (asked.phase === "idle") return null;
  const { plan, title } = asked;
  return <section className="gv-plan" ref={card} aria-label="계획" data-testid="gv-plan">
    <strong>{title}</strong>
    <ul>{planLines(plan, branch).map((line) => <li key={line}>{line}</li>)}{plan.blockers.map((blocker) => <li key={blocker.code} className="error">{blockerText(blocker)}</li>)}</ul>
    <div className="gv-buttons">
      <button type="button" className="gv-primary" disabled={plan.blockers.length > 0} onClick={() => repo.run(plan)}>실행</button>
      <button type="button" onClick={repo.cancel}>취소</button>
    </div>
  </section>;
}

export function Notice({ repo }: { repo: Repo }) {
  const { notice } = repo;
  if (!notice) return null;
  return <div className={`gv-notice${notice.failed ? " error" : ""}`} role="status">
    <span>{notice.record?.status === "aborted" ? "중단했습니다. 시작하기 전의 자리로 돌아갔습니다." : notice.text}</span>
    {notice.record?.status === "done" && notice.record.undoOf === null && <button type="button" onClick={() => repo.undo(notice.record!.opId)}>되돌리기</button>}
    <button type="button" className="gv-icon" title="알림 닫기" aria-label="알림 닫기" onClick={repo.dismiss}><Icon name="close" size={13} /></button>
  </div>;
}

/** 끝나지 않은 git 작업이다. 이어 가는 단추가 여기에 있다. 지금 제품에서는 접힌 "작업 기록" 안에 있다. */
export function Unfinished({ repo }: { repo: LoadedRepo }) {
  const { progress, records } = repo.read;
  if (!progress.operationInProgress) return null;
  const paused = records.find((record) => record.status === "paused");
  const from = paused?.operation.kind === "merge" ? repo.read.page.refs.find((ref) => ref.kind === "local_branch" && ref.target === (paused.operation as { source: string }).source)?.name : null;
  return <section className="gv-unfinished" data-testid="gv-unfinished">
    <strong><Icon name="alert" size={14} /> {from ? `${from} 합치기` : progress.operationInProgress}를 끝내지 않았습니다</strong>
    <p>{progress.conflictedFiles > 0 ? `충돌 파일 ${progress.conflictedFiles}개를 고친 뒤에 계속하세요.` : "충돌이 없습니다. 계속할 수 있습니다."}</p>
    <div className="gv-buttons">
      {progress.conflictedFiles > 0 && <button type="button" className="gv-primary" onClick={() => openPanel("review")}>충돌 파일 보기</button>}
      {paused && <button type="button" onClick={() => repo.resolve(paused.opId, "continue")}>계속</button>}
      {paused && <button type="button" onClick={() => repo.resolve(paused.opId, "abort")}>전체 중단</button>}
    </div>
  </section>;
}

export function Failed({ message, retry }: { message: string; retry(): void }) {
  return <section className="gv-empty" data-testid="gv-failed">
    <strong>커밋을 읽지 못했습니다.</strong>
    <p className="muted">저장소를 잠깐 읽지 못하는 때가 있습니다. 창이 열려 있는 동안 저절로 다시 읽습니다.</p>
    <button type="button" onClick={retry}>다시 시도</button>
    <details><summary>git 의 글</summary><code>{message}</code></details>
  </section>;
}

function Chip({ label, short }: { label: GitRefLabel; short: boolean }) {
  const synced = label.syncedRemotes.length > 0 ? ` (${label.syncedRemotes.join(", ")} 와 같은 커밋)` : "";
  const text = label.kind === "backup" ? "백업" : label.kind === "stash" ? "치워 둔 변경" : label.head && short ? "지금" : label.name;
  return <span className={`git-ref git-ref-${label.kind}${label.head ? " git-ref-current" : ""}`} title={`${label.name}${synced}`}>{text}</span>;
}

function Lanes({ row, width, head, planned }: { row: GitGraphRow; width: number; head: boolean; planned: boolean }) {
  return <svg className="git-graph-cell" width={width} height={ROW_HEIGHT} aria-hidden="true">
    {rowPaths(row).map((path, index) => <path key={index} d={path.d} className={`git-lane-${laneColorIndex(path.colorLane)}`} />)}
    <circle cx={laneX(row.lane)} cy={ROW_HEIGHT / 2} r={NODE_RADIUS} className={`git-node git-lane-${laneColorIndex(row.lane)}${head ? " git-node-head" : ""}`} />
    {planned && <circle cx={laneX(row.lane)} cy={ROW_HEIGHT / 2} r={NODE_RADIUS + 3} className="git-node-planned" />}
  </svg>;
}

export interface ListProps {
  repo: LoadedRepo; branch: Branch; selected: string | null;
  /** 지금 브랜치의 이름이 위에 있으면 라벨을 "지금" 으로 줄인다. */
  short?: boolean;
  dim?: (row: GitGraphRow) => boolean;
  query: string;
  picks: readonly string[] | null; togglePick(id: string): void;
  onSelect(id: string): void;
  /** 고른 줄 아래에 펼치는 내용이다 (시안 B). */
  below?: (row: GitGraphRow) => ReactNode;
}

export function CommitList({ repo, branch, selected, short = false, dim, query, picks, togglePick, onSelect, below }: ListProps) {
  const { page } = repo.read;
  const labels = useMemo(() => refLabels(page.refs, page.head), [page]);
  const badges = useMemo(() => threadBadges(page.worktrees, FOLDERS), [page]);
  const width = graphWidth(page.rows), now = Date.now();
  const found = query.trim() === "" ? null : new Set(findRows(page.rows, labels, query).map((index) => page.rows[index]!.id));
  const planned = repo.asked.phase === "planned" ? repo.asked.plan.after?.commit ?? null : null;
  const list = useRef<HTMLDivElement>(null);
  // 찾거나 고르면 첫 줄이 보이게 한다.
  useEffect(() => { list.current?.querySelector('.gv-row:not([data-dim="true"])')?.scrollIntoView({ block: "nearest" }); }, [query, dim]);
  if (page.rows.length === 0) return <p className="muted work-section">필터에 맞는 커밋이 없습니다.</p>;
  return <div className="gv-list" ref={list} role="list" aria-label="커밋" data-testid="gv-list">
    {page.rows.map((row) => {
      const faint = row.outsideFilter || row.backupOnly || (found !== null && !found.has(row.id)) || dim?.(row) === true;
      const open = selected === row.id;
      return <div key={row.id} role="listitem">
        <div className="gv-row" data-selected={open} data-dim={faint}>
          <span className="gv-gutter">{picks !== null ? <input type="checkbox" aria-label={`고르기: ${row.subject}`} checked={picks.includes(row.id)} onChange={() => togglePick(row.id)} />
            : branch.unpushed?.has(row.id) && <span className="gv-unpushed" title="아직 push 하지 않은 커밋입니다" role="img" aria-label="push 전">↑</span>}</span>
          <Lanes row={row} width={width} head={row.id === page.head} planned={planned === row.id} />
          <button type="button" className="gv-row-main" aria-expanded={below ? open : undefined} title={row.subject} onClick={() => picks !== null ? togglePick(row.id) : onSelect(row.id)} data-testid="gv-row">
            {labels.get(row.id)?.map((label) => <Chip key={`${label.kind}:${label.name}`} label={label} short={short} />)}
            <span className="git-row-subject">{row.subject}</span>
          </button>
          {/* 지금 열린 스레드의 단추는 할 일이 없으므로 빼고, 다른 스레드의 것만 둔다. */}
          {badges.get(row.id)?.filter((badge: GitThreadBadge) => badge.threadId !== "thr_stock").map((badge) => <button key={badge.threadId} type="button" className="gv-icon" title={`스레드 열기: ${badge.title}`} aria-label={`스레드 열기: ${badge.title}`} onClick={() => openThread(1)}><Icon name="message" size={13} /></button>)}
          <span className="git-row-time muted">{relativeTime(row.authorTime, now)}</span>
        </div>
        {open && below?.(row)}
      </div>;
    })}
  </div>;
}

/** 찾기, 필터, 드물게 쓰는 것의 메뉴이다. */
export function ListTools({ repo, query, setQuery, picking, setPicking }: { repo: LoadedRepo; query: string; setQuery(value: string): void; picking: boolean; setPicking(value: boolean): void }) {
  const [filtering, setFiltering] = useState(false);
  const summary = filterSummary(repo.filter);
  return <>
    <div className="gv-tools">
      <input type="search" value={query} placeholder="제목, 작성자, sha, 브랜치로 찾기" aria-label="커밋 찾기" onChange={(event) => setQuery(event.target.value)} />
      <button type="button" aria-expanded={filtering} data-on={summary !== null} onClick={() => setFiltering(!filtering)}>필터</button>
      <button type="button" aria-pressed={picking} onClick={() => setPicking(!picking)}>여러 개 고르기</button>
    </div>
    {filtering && <div className="gv-filter"><GraphFilters key={summary} cwd={WORKSPACE} applied={repo.filter} refs={repo.read.page.refs} apply={repo.setFilter} /></div>}
    {summary && <div className="git-filter-strip" role="status"><span title={summary}>필터: {summary}</span><button type="button" onClick={() => repo.setFilter(ALL_HISTORY)}>필터 지우기</button></div>}
  </>;
}

export function RepoMenu({ repo, onLog }: { repo: LoadedRepo; onLog(): void }) {
  const [cleaning, setCleaning] = useState(false);
  const stash = repo.read.page.refs.find((ref) => ref.kind === "stash");
  return <>
    <button type="button" className="gv-icon" title="새로 고침" aria-label="새로 고침" onClick={repo.reload}><Icon name="refresh" size={14} /></button>
    <PopMenu name="저장소 작업" icon="more" testId="gv-menu">{(close) => <>
      <MenuItem onClick={() => { close(); repo.ask({ kind: "stash_save" }, "변경 치워 두기 (stash)"); }}>변경 치워 두기 (stash)</MenuItem>
      {stash && <MenuItem onClick={() => { close(); repo.ask({ kind: "stash_apply", source: stash.target }, "치워 둔 변경 가져오기 (stash apply)"); }}>치워 둔 변경 가져오기</MenuItem>}
      <MenuItem disabled={repo.read.records.length === 0} onClick={() => { close(); onLog(); }}>작업 기록 {repo.read.records.length}개</MenuItem>
      <MenuItem onClick={() => { close(); setCleaning(true); }}>브랜치 정리</MenuItem>
    </>}</PopMenu>
    {cleaning && <BranchCleanup cwd={WORKSPACE} close={() => setCleaning(false)} onDeleted={repo.reload} />}
  </>;
}

export function LogView({ repo, onBack }: { repo: LoadedRepo; onBack(): void }) {
  return <><div className="gv-cover-head"><button type="button" onClick={onBack}>뒤로</button><strong>작업 기록</strong></div>
    <ul className="gv-log">{repo.read.records.map((record: GitOperationRecord) => <li key={record.opId}><span>{recordTitle(record)}</span><span className="muted">{recordStatus(record)}</span>
      {record.status === "done" && record.undoneBy === null && record.undoOf === null && <button type="button" onClick={() => repo.undo(record.opId)}>되돌리기</button>}</li>)}</ul></>;
}

/** 커밋 하나로 할 수 있는 일이다. 지금 쓸 만한 것은 단추이고 나머지는 메뉴이다. */
export function CommitTools({ repo, branch, row }: { repo: LoadedRepo; branch: Branch; row: GitGraphRow }) {
  const { page } = repo.read;
  const actions = commitActions(row.id, page.refs, page.head, page.worktrees);
  const stash = page.refs.some((ref) => ref.kind === "stash" && ref.target === row.id);
  // 지금 브랜치에 이미 있는 커밋은 가져오거나 합칠 것이 없다.
  const mine = useMemo(() => isAncestor(page.rows, row.id, page.head), [page, row.id]);
  const merges = row.parents.length > 1;
  const where = branch.name ?? "지금 자리";
  const reset = actions.reset;
  return <div className="gv-buttons" data-testid="gv-commit-tools">
    {stash && <button type="button" className="gv-primary" onClick={() => repo.ask({ kind: "stash_apply", source: row.id }, "치워 둔 변경 가져오기 (stash apply)")}>치워 둔 변경 가져오기</button>}
    {!stash && !mine && !merges && <button type="button" onClick={() => repo.ask({ kind: "cherry_pick", commits: [row.id] }, `${where} 에 이 커밋만 가져오기 (cherry-pick)`)}>이 커밋만 가져오기</button>}
    {!stash && !mine && reset && <button type="button" onClick={() => repo.ask({ kind: "merge", source: row.id }, `${where} 에 여기까지 합치기 (merge)`)}>여기까지 합치기</button>}
    {!stash && mine && reset && <button type="button" data-danger onClick={() => repo.ask(reset.operation, `${where} · 여기로 옮기기 (reset)`)}>여기로 옮기기 (reset)</button>}
    {actions.checkoutBranches.map(({ operation, branch: name }) => <button key={name} type="button" onClick={() => repo.ask(operation, `체크아웃: ${name}`)}>체크아웃: {name}</button>)}
    <PopMenu name="다른 작업" label icon="more" testId="gv-commit-menu">{(close) => {
      const pick = (operation: GitOperation, title: string) => () => { close(); repo.ask(operation, title); };
      return <>
        <MenuItem onClick={() => { close(); copyText(row.id, "sha 를 복사했습니다"); }}>sha 복사</MenuItem>
        {actions.checkoutCommit && <MenuItem onClick={pick(actions.checkoutCommit, "이 커밋의 파일 보기 (checkout)")}>브랜치 없이 이 커밋의 파일 보기</MenuItem>}
        {!mine && reset && <MenuItem onClick={pick({ kind: "realign", base: row.id, commits: ownSince(row.id) }, `${where} · 이 커밋 위로 옮기기 (rebase)`)}>이 커밋 위로 옮기기 (rebase): {where}</MenuItem>}
        {!mine && reset && <MenuItem onClick={pick(reset.operation, `${where} · 여기로 옮기기 (reset)`)}>여기로 옮기기 (reset): {where}</MenuItem>}
        {actions.movableBranches.map((name) => <MenuItem key={name} onClick={pick({ kind: "move_branch", branch: name, target: row.id }, `브랜치를 여기로 옮기기: ${name}`)}>브랜치를 여기로 옮기기: {name}</MenuItem>)}
      </>;
    }}</PopMenu>
  </div>;
}

function isAncestor(rows: readonly GitGraphRow[], id: string, head: string | null): boolean {
  const parents = new Map(rows.map((row) => [row.id, row.parents]));
  const queue = head ? [head] : [], seen = new Set<string>();
  for (let next = queue.pop(); next !== undefined; next = queue.pop()) {
    if (next === id) return true;
    if (!seen.has(next)) { seen.add(next); queue.push(...(parents.get(next) ?? [])); }
  }
  return false;
}

/** 커밋의 글과 변경이다. */
export function CommitBody({ repo, branch, row, open }: { repo: LoadedRepo; branch: Branch; row: GitGraphRow; open: boolean }) {
  const detail = useMemo(() => repo.detail(row.id), [row.id]);
  const files = useMemo(() => parseGitDiff(detail?.diff ?? ""), [detail]);
  if (!detail) return <p className="muted">이 커밋은 저장소에 없습니다.</p>;
  const [subject, ...rest] = detail.message.split("\n");
  const body = rest.join("\n").trim();
  const facts = [detail.authorName, relativeTime(detail.authorTime, Date.now()), shortSha(row.id), branch.ahead.has(row.id) && "이 브랜치의 커밋", branch.behind.has(row.id) && `${branch.base} 의 새 커밋`, branch.unpushed?.has(row.id) && "push 전", row.parents.length > 1 && "첫 부모와 비교한 변경"].filter(Boolean);
  return <div className="gv-body">
    {open && <h3>{subject}</h3>}
    {body && <p className="gv-message">{body}</p>}
    <p className="muted gv-facts">{facts.join(" · ")}</p>
    {files.length === 0 ? <p className="muted">변경한 파일이 없습니다.</p> : <DiffFileList files={files} defaultOpen={open} />}
  </div>;
}

/** 패널 전체에 보이는 커밋 하나이다 (시안 A, C). */
export function CommitCover({ repo, branch, rows, id, onSelect, onBack }: { repo: LoadedRepo; branch: Branch; rows: readonly GitGraphRow[]; id: string; onSelect(id: string): void; onBack(): void }) {
  const index = rows.findIndex((row) => row.id === id), row = rows[index] ?? repo.read.page.rows.find((each) => each.id === id)!;
  const step = (to: number) => rows[to] && (() => { repo.cancel(); onSelect(rows[to]!.id); });
  return <>
    <div className="gv-cover-head"><button type="button" onClick={() => { repo.cancel(); onBack(); }} data-testid="gv-back">목록</button>
      <span className="muted">{index + 1} / {rows.length}</span>
      <button type="button" disabled={index <= 0} onClick={step(index - 1) || undefined}>위 커밋</button>
      <button type="button" disabled={index >= rows.length - 1} onClick={step(index + 1) || undefined}>아래 커밋</button></div>
    <div className="gv-scroll" key={id}><CommitBody repo={repo} branch={branch} row={row} open /></div>
    <div className="gv-foot"><Notice repo={repo} /><PlanCard repo={repo} branch={branch} />{repo.asked.phase === "idle" && <CommitTools repo={repo} branch={branch} row={row} />}</div>
  </>;
}

/** 여러 커밋을 고르는 동안의 막대이다. */
export function PickBar({ repo, branch, picks, done }: { repo: LoadedRepo; branch: Branch; picks: readonly string[]; done(): void }) {
  return <div className="gv-foot"><PlanCard repo={repo} branch={branch} />{repo.asked.phase === "idle" && <div className="gv-buttons">
    <span className="gv-grow">커밋 {picks.length}개를 골랐습니다.</span>
    <button type="button" className="gv-primary" disabled={picks.length === 0} onClick={() => repo.ask({ kind: "cherry_pick", commits: picks }, `${branch.name ?? "지금 자리"} 에 커밋 ${picks.length}개 가져오기 (cherry-pick)`)}>가져오기</button>
    <button type="button" onClick={done}>고르기 끝내기</button></div>}</div>;
}

/** 시안의 틀이다. 읽지 못한 때는 모든 시안이 같다. */
export function Frame({ repo, children }: { repo: Repo; children(repo: LoadedRepo): ReactNode }) {
  return <aside className="work-panel gv" data-testid="git-graph-panel">
    {repo.read.ok ? children(repo as LoadedRepo) : <Failed message={repo.read.message} retry={repo.reload} />}
  </aside>;
}
