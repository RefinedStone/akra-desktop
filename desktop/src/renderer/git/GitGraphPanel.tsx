// 커밋 그래프 패널이다 (plan 27, plan 62 시안 A). 맨 위는 지금 브랜치의 자리이다: 기준 브랜치와의 차이와 그 새 커밋을 받는 단추. 그
// 아래에 커밋을 그래프로 보인다. 저장소를 고치는 일은 모두 계획을 먼저 보이고 Gateway 의 작업 엔진이 한다 (`GitOperationViews.tsx`).
// 긴 이력은 보이는 줄만 그린다. 끝에 가까워지면 다음 쪽을 읽는다. 저장소가 바뀌었는지 주기적으로 보고, 바뀌면 보던 자리를 지키며 다시
// 읽는다. 커밋을 누르면 그 커밋이 패널 전체에 열린다. 넓은 패널에서는 목록의 옆에 열린다. 목록은 뒤에 그대로 있어서 보던 자리가 남는다.
// 최대화하면 왼쪽에 ref 목록을 더한다 (plan 27 §7.2). 열린 계획은 결과의 자리를 점선으로 그린다 (§7.4 의 2).
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { t } from "../../shared/i18n";
import { copyText } from "../conversation/copyText";
import { commitPictures } from "../conversation/BranchCommits";
import { parseGitDiff } from "../conversation/diff";
import { useViewingLocation } from "../conversation/viewingLocation";
import { DiffFileList, DiffStyleToggle } from "../conversation/DiffView";
import { usePendingReference } from "../session/akraReferences";
import { toast } from "../session/uiStore";
import { useDesktopStore } from "../session/desktopStore";
import { useTurnInWorktree } from "../session/turnInWorktree";
import type { GatewayRequest } from "../work/notionHub";
import { fullTime, headName, relativeTime, shortSha, unfinishedWork, type GitCommitDetail, type GitGraphRow, type GitRef, type GitRefKind, type GitWorktree, type LoadedGitGraph } from "./gitGraph";
import { BranchCard } from "./BranchCard";
import { neighborRow } from "./branchDistance";
import { CommitActionsView } from "./CommitActionsView";
import { OperationLogView, OperationNoticeLine, PlanCard, UnfinishedWork } from "./GitOperationViews";
import { PICK_LIMIT } from "./gitOperations";
import { type BranchDistance, useBranchDistance } from "./useBranchDistance";
import { useGitOperationLog } from "./useGitOperationLog";
import { useGitPlan } from "./useGitPlan";
import { GraphFilters } from "./GraphFilters";
import { ALL_HISTORY, branchName, filterSummary, type GraphFilter, readGraphView, saveGraphView } from "./graphView";
import { GIT_GRAPH_METHOD } from "./gitGraph";
import { GraphRows } from "./GraphRows";
import { type CommitDetailState, type GraphStart, useCommitDetail, useGitGraph } from "./useGitGraph";

/** 이보다 많은 파일은 접어 둔다. 한 번에 다 그리면 느리다. */
const OPEN_FILES = 10;

function CommitDetailBody({ cwd, commit, detail, marks, onSelect }: { cwd: string | null; commit: string; detail: GitCommitDetail; /** 지금 브랜치에서 이 커밋의 뜻이다. */ marks: readonly string[]; onSelect(commit: string): void }) {
  const files = useMemo(() => parseGitDiff(detail.diff), [detail.diff]);
  const [subject = "", ...rest] = detail.message.split("\n");
  const body = rest.join("\n").trim();
  const committer = detail.committerName !== "" && detail.committerName !== detail.authorName ? t("git.committedBy", { name: detail.committerName }) : null;
  const merged = detail.parents.length > 1 ? t("git.firstParent") : null;
  return (
    <div className="git-cover-body" tabIndex={0} role="region" aria-label={t("git.commitContent")}>
      <div data-testid="git-commit-message">
        <h3>{subject}</h3>
        {body && <p className="git-detail-message">{body}</p>}
      </div>
      <p className="muted" title={fullTime(detail.authorTime)}>
        {[detail.authorEmail ? `${detail.authorName} <${detail.authorEmail}>` : detail.authorName, relativeTime(detail.authorTime, Date.now()), committer, ...marks, merged].filter(Boolean).join(" · ")}
      </p>
      {detail.parents.length > 0 && (
        <p className="muted git-buttons">
          {t("git.parents")}
          {detail.parents.map((parent) => (
            <button key={parent} type="button" title={parent} onClick={() => onSelect(parent)} data-testid="git-commit-parent">
              <code>{shortSha(parent)}</code>
            </button>
          ))}
        </p>
      )}
      {detail.diffTooLarge && <p className="muted">{t("git.diffTooLarge")}</p>}
      {!detail.diffTooLarge && files.length === 0 && <p className="muted">{t("git.noFiles")}</p>}
      {files.length > 0 && <DiffFileList files={files} defaultOpen={files.length <= OPEN_FILES} {...(cwd && { pictures: commitPictures(window.akra, cwd, commit) })} />}
    </div>
  );
}

interface CommitDetailProps {
  cwd: string | null;
  commit: string;
  state: CommitDetailState;
  marks: readonly string[];
  /** 아래에 두는 계획과 단추이다. */
  foot: ReactNode;
  /** 위와 아래의 커밋이다. 없으면 `null` 이다. */
  previous: string | null;
  next: string | null;
  onSelect(commit: string): void;
  onClose(): void;
}

/** 연 커밋 하나이다. 좁은 패널에서는 목록을 덮는다. */
function CommitDetail({ cwd, commit, state, marks, foot, previous, next, onSelect, onClose }: CommitDetailProps) {
  const cover = useRef<HTMLElement>(null);
  // 목록이 가려졌으면 키보드를 여기로 옮긴다. 넓은 패널에서는 목록에 남긴다.
  useEffect(() => {
    const list = cover.current?.parentElement?.querySelector(".git-graph-list");
    if (list && getComputedStyle(list).visibility === "hidden") cover.current?.focus({ preventScroll: true });
  }, []);
  return (
    <section className="git-cover" ref={cover} tabIndex={-1} aria-label={t("git.commitDetails")} data-testid="git-commit-detail"
      onKeyDown={(event) => {
        // 내용 안의 화살표는 스크롤이다.
        if (event.target !== event.currentTarget || (event.key !== "ArrowUp" && event.key !== "ArrowDown")) return;
        event.preventDefault();
        const to = event.key === "ArrowUp" ? previous : next;
        if (to) onSelect(to);
      }}>
      <div className="git-cover-head">
        <button type="button" onClick={onClose} data-testid="git-commit-close">{t("git.backToList")}</button>
        <button type="button" disabled={previous === null} onClick={() => previous && onSelect(previous)}>{t("git.commitAbove")}</button>
        <button type="button" disabled={next === null} onClick={() => next && onSelect(next)} data-testid="git-commit-next">{t("git.commitBelow")}</button>
        <button type="button" title={`${t("git.copySha")}: ${commit}`} onClick={() => copyText(commit, t("git.shaCopied"))}><code>{shortSha(commit)}</code></button>
        <DiffStyleToggle />
      </div>
      {(state.phase === "loading" || state.phase === "idle") && <p className="muted git-cover-body">{t("common.loading")}</p>}
      {state.phase === "missing" && <p className="muted git-cover-body">{t("git.commitMissing")}</p>}
      {state.phase === "failed" && <p className="error git-cover-body" data-testid="git-commit-error">{state.message}</p>}
      {state.phase === "loaded" && <CommitDetailBody key={commit} cwd={cwd} commit={commit} detail={state.detail} marks={marks} onSelect={onSelect} />}
      <div className="git-foot">{foot}</div>
    </section>
  );
}

/** 읽지 못한 때이다. 패널이 열려 있는 동안 저절로 다시 읽는다. */
function GraphFailed({ message, branch, retry }: { message: string; /** 필터의 브랜치이다. */ branch: string | null; retry(): void }) {
  const gone = message.startsWith("the working folder does not exist");
  return (
    <section className="git-graph-failed" data-testid="git-graph-error">
      <strong>{gone ? t("git.noFolder") : t("git.commitsUnreadable")}</strong>
      <p className="muted">{branch ? t("git.filterFailed", { branch })
        : gone ? t("git.folderGoneHint") : t("git.readsAgain")}</p>
      <button type="button" onClick={retry}>{t("common.retry")}</button>
      <details><summary>{t("git.gitText")}</summary><code>{message}</code></details>
    </section>
  );
}

/** 지금 브랜치에서 이 커밋의 뜻이다. */
function commitMarks(commit: string, distance: BranchDistance): string[] {
  if (distance.phase !== "known") return [];
  return [
    ...(distance.own?.some((row) => row.id === commit) ? [t("git.ownCommit")] : []),
    ...(distance.base && distance.incoming?.some((row) => row.id === commit) ? [t("git.baseCommit", { base: distance.base.ref })] : []),
    ...(distance.published && distance.unpushed.has(commit) ? [t("git.notPushed")] : []),
  ];
}

const REF_GROUPS: readonly { kind: GitRefKind; title: string }[] = [
  { kind: "local_branch", title: t("git.local") },
  { kind: "remote_branch", title: t("common.remote") },
  { kind: "tag", title: t("git.tag") },
  { kind: "stash", title: "stash" },
  { kind: "backup", title: t("git.backup") },
];

/** 최대화한 패널의 왼쪽 ref 목록이다. 누르면 그 커밋을 고른다. */
function RefList({ refs, worktrees, selected, onSelect }: { refs: readonly GitRef[]; worktrees: readonly GitWorktree[]; selected: string | null; onSelect(commit: string): void }) {
  const item = (key: string, commit: string | null, name: string, title: string, head: boolean) => (
    <button key={key} type="button" className={`git-ref-item${commit !== null && commit === selected ? " selected" : ""}`} title={title} disabled={commit === null} onClick={() => commit && onSelect(commit)} data-testid="git-ref-item">
      <span className="git-ref-item-name">{name}</span>
      {head && <span className="git-ref-item-head">{t("git.now")}</span>}
    </button>
  );
  return (
    <nav className="git-ref-list" aria-label={t("git.refList")} data-testid="git-ref-list">
      {REF_GROUPS.map(({ kind, title }) => {
        const group = refs.filter((ref) => ref.kind === kind);
        return (
          group.length > 0 && (
            <section key={kind}>
              <h3>
                {title} <span className="muted">{group.length}</span>
              </h3>
              {group.map((ref) => item(ref.name, ref.target, ref.name, ref.name, ref.head))}
            </section>
          )
        );
      })}
      {worktrees.length > 0 && (
        <section>
          <h3>
            worktree <span className="muted">{worktrees.length}</span>
          </h3>
          {worktrees.map((worktree) => item(worktree.path, worktree.head, worktree.branch ?? (worktree.head ? shortSha(worktree.head) : worktree.path), worktree.path, false))}
        </section>
      )}
    </nav>
  );
}

export interface GitGraphPanelProps {
  request: GatewayRequest;
  cwd: string | null;
  /** 패널을 최대화했다. 왼쪽에 ref 목록을 더한다. */
  maximized: boolean;
  /** 이 폴더의 커밋하지 않은 변경의 파일 수이다. 모르면 `null` 이다. */
  changes: number | null;
  openThreadId: string | null;
  /** "커밋하지 않은 변경" 줄을 누르면 부른다. */
  onOpenChanges(): void;
  onOpenThread(threadId: string): void;
}

const graphViewStorage = () => window.localStorage;
const NOTHING: ReadonlySet<string> = new Set();
const NO_ROWS: readonly GitGraphRow[] = [];
const unknownPush = () => null;
/** 화면이 보인 HEAD 의 자리이다. 계획이 다른 자리의 것이면 보이지 않는다. */
const planPlace = ({ head, refs }: LoadedGitGraph) => ({ commit: head, branch: refs.find((ref) => ref.kind === "local_branch" && ref.head)?.name ?? null });
type Scope = "all" | "own" | "incoming";
/** 폴더마다 마지막에 연 커밋과 보던 범위이다. 패널을 닫거나 다른 탭에 갔다 와도 같은 곳을 보인다. 창의 메모리에만 둔다. */
const lastPlaces = new Map<string, GraphStart & { readonly scopeId: Scope }>();

export function GitGraphPanel(props: GitGraphPanelProps) {
  return <RepositoryGraph key={props.cwd} {...props} />;
}

function RepositoryGraph({ request, cwd, maximized, changes, openThreadId, onOpenChanges, onOpenThread }: GitGraphPanelProps) {
  // 스레드 목록의 폴더들이다. 작업 트리의 커밋에 스레드 배지를 붙이는 데 쓴다. 패널이 열려 있을 때만 구독한다.
  const folders = useDesktopStore((state) => state.folders);
  const [filter, setFilter] = useState(() => readGraphView(cwd, graphViewStorage));
  const applyFilter = (value: GraphFilter) => { if (cwd) saveGraphView(cwd, value, graphViewStorage); setFilter(value); };
  // 필터를 폼 밖에서 지우면 폼도 새로 그린다.
  const [cleared, setCleared] = useState(0);
  const applied = filterSummary(filter);
  const filteredRead = useCallback<GatewayRequest>((method, params) => request(method, method === GIT_GRAPH_METHOD && filter !== ALL_HISTORY && typeof params === "object" && params !== null ? { ...params, filter } : params), [request, filter]);
  const [before] = useState(() => lastPlaces.get(cwd ?? ""));
  const graph = useGitGraph(filteredRead, cwd, before);
  const { state, reload } = graph;
  const loaded = state.phase === "loaded" && state.repository ? state : null;

  // 맞지 않는 커밋을 숨기면 줄 사이가 비므로, 남은 줄로는 갈라진 자리를 정할 수 없다.
  const history = !loaded || (filter.hide && applied) ? NO_ROWS : loaded.rows;

  // 연 커밋과 작업 기록은 같은 자리를 쓴다. `picks` 는 "여러 개 고르기" 중에 고른 커밋이다.
  const [opened, setOpened] = useState(before?.commit ?? null);
  const [logOpen, setLogOpen] = useState(false);
  const [picks, setPicks] = useState<readonly string[] | null>(null);
  const selected = opened !== null && (!filter.hide || loaded?.rows.some((row) => row.id === opened)) ? opened : null;
  const detail = useCommitDetail(request, cwd, selected);
  useViewingLocation("graph", cwd && selected ? { kind: "commit", cwd, commit: selected } : null);

  // 저장소가 아닌 폴더의 일지는 읽지 않는다. Gateway 는 일지를 읽을 때 그 폴더의 runtime 디렉터리를 만든다.
  const log = useGitOperationLog(request, loaded && cwd, graph.refresh);
  // 끝난 뒤에는 고른 커밋의 sha 가 바뀌었을 수 있다.
  const plan = useGitPlan(request, cwd, loaded && planPlace(loaded), log, graph.refresh, () => setPicks(null));
  const { cancel } = plan;
  const select = useCallback((commit: string) => { cancel(); setLogOpen(false); setOpened(commit); }, [cancel]);
  const panel = useRef<HTMLElement>(null);
  const backToList = () => {
    cancel();
    flushSync(() => { setOpened(null); setLogOpen(false); });
    panel.current?.querySelector<HTMLElement>(".git-graph-scroll")?.focus({ preventScroll: true });
  };
  const togglePick = (id: string) => { cancel(); setPicks((now) => now && (now.includes(id) ? now.filter((each) => each !== id) : [...now, id])); };

  // 답변의 `akra:commit` 버튼이다. 짧은 sha 는 읽은 줄에서 찾는다. Gateway 의 상세 조회는 전체 sha 만 받으므로,
  // 읽지 않은 커밋은 전체 sha 일 때만 연다.
  usePendingReference("commit", state.phase === "loaded", ({ sha }) => {
    const row = loaded?.rows.find((item) => item.id.startsWith(sha));
    if (row) select(row.id);
    else if (sha.length === 40 || sha.length === 64) select(sha);
    else toast(t("git.shaNotListed", { sha }));
  });

  const turnRunning = useTurnInWorktree(cwd, loaded?.worktrees ?? null);
  const busyReason = turnRunning ? t("git.turnRunning") : null;
  const distance = useBranchDistance(cwd, loaded, history);
  const known = distance.phase === "known" ? distance : null;
  const [scopeId, setScopeId] = useState<Scope>(before?.scopeId ?? "all");
  useEffect(() => {
    // 범위는 갈라진 자리까지 읽은 줄로 센다.
    const rows = !loaded ? before?.rows ?? 0 : scopeId === "all" ? loaded.rows.findIndex(({ id }) => id === opened) + 1 : loaded.rows.length;
    if (cwd) lastPlaces.set(cwd, { commit: opened, scopeId, rows });
  }, [cwd, opened, scopeId, loaded, before]);
  const scopeRows = scopeId === "own" ? known?.own : scopeId === "incoming" ? known?.incoming : null;
  const scope = useMemo(() => scopeRows ? new Set(scopeRows.map((row) => row.id)) : null, [scopeRows]);
  const [findSlot, setFindSlot] = useState<HTMLElement | null>(null);

  const disabled = plan.running || log.working;
  const planCard = <PlanCard plan={plan} isPushed={known?.isPushed ?? unknownPush} blockedBy={busyReason ?? (log.working ? t("git.waitingAction") : null)} />;
  const quiet = plan.state.phase === "idle" || plan.state.phase === "failed";
  const notice = loaded && cwd && <OperationNoticeLine log={log} cwd={cwd} busyReason={busyReason} />;
  const noticeInDetail = selected !== null && plan.place === "commit";
  // 첫 커밋 전에도 보인다. 커밋이 있으면 줄 목록의 맨 위에 둔다.
  const uncommitted = loaded && changes !== null && changes > 0 && (
    <button type="button" className="git-uncommitted" onClick={onOpenChanges} data-testid="git-graph-uncommitted">
      {t("git.uncommitted", { count: changes })}
    </button>
  );
  const total = loaded && `${loaded.rows.length}${loaded.next === null ? "" : "+"}`;
  return (
    <aside className="work-panel git-graph-panel" ref={panel} data-testid="git-graph-panel">
      {/* 좁은 패널과 최대화가 같은 틀을 쓴다. 최대화를 바꿔도 그래프의 스크롤과 찾기가 남는다. */}
      <div className="git-graph-columns">
        {maximized && loaded && <RefList refs={loaded.refs} worktrees={loaded.worktrees} selected={selected} onSelect={select} />}
        <div className="git-graph-main">
          <div className="git-graph-list">
            {loaded && cwd && (
              <BranchCard cwd={cwd} graph={loaded} history={history} current={headName(loaded.refs, loaded.head)} distance={distance} disabled={disabled} records={log.records.length}
                idle={quiet && !graph.progress?.operation} ask={plan.ask} onReload={reload} onChanged={graph.refresh} onLog={() => { cancel(); setOpened(null); setLogOpen(true); }}>
                <UnfinishedWork parts={unfinishedWork(graph.progress, loaded.refs, loaded.head)} progress={graph.progress} log={log} cwd={cwd} busyReason={busyReason} />
                {!noticeInDetail && !logOpen && notice}
                {plan.place === "branch" && planCard}
              </BranchCard>
            )}
            {/* 필터의 폼은 그래프를 다시 읽는 동안에도, 읽지 못한 때에도 남는다. */}
            {cwd && (
              <div className="git-graph-tools">
                <div className="git-find-slot" ref={setFindSlot} />
                <GraphFilters key={cleared} cwd={cwd} applied={filter} refs={loaded?.refs ?? []} apply={applyFilter} />
                {loaded && loaded.rows.length > 0 && <button type="button" aria-pressed={picks !== null} onClick={() => { cancel(); setPicks(picks === null ? [] : null); }} data-testid="git-pick-toggle">{t("git.pickMany")}</button>}
              </div>
            )}
            {applied && (
              <div className="git-filter-strip" role="status" data-testid="git-filter-strip">
                <span title={applied}>{t("git.filterIs", { filter: applied })}</span>
                <button type="button" onClick={() => { applyFilter(ALL_HISTORY); setCleared(cleared + 1); }}>{t("git.clearFilter")}</button>
              </div>
            )}
            {state.phase === "idle" && <p className="muted work-section">{t("git.graphIntro")}</p>}
            {state.phase === "loading" && <p className="muted work-section">{t("common.loading")}</p>}
            {state.phase === "failed" && <GraphFailed message={state.message} branch={filter.branch.kind === "branch" ? branchName(filter.branch.name) : null} retry={reload} />}
            {state.phase === "loaded" && !state.repository && <p className="muted work-section">{t("git.notRepositoryHere")}</p>}
            {loaded && loaded.rows.length === 0 && (
              <>
                {uncommitted}
                <p className="muted work-section">{applied ? t("git.noMatch") : t("git.noCommits")}</p>
              </>
            )}
            {loaded && loaded.rows.length > 0 && <>
              <div className="git-scopes segmented" role="group" aria-label={t("git.shownCommits")}>
                {([["all", t("git.scopeAll"), total], ...(known?.base ? [["own", t("git.scopeOwn"), known.ahead], ["incoming", t("git.baseCommit", { base: known.base.name }), known.behind]] as const : [])] as const).map(([id, label, count]) => {
                  const unread = (id === "own" && !known?.own) || (id === "incoming" && !known?.incoming);
                  return (
                    <button key={id} type="button" className={scopeId === id ? "selected" : undefined} aria-pressed={scopeId === id} disabled={unread || count === 0} onClick={() => setScopeId(id)} data-testid={`git-scope-${id}`}
                      title={unread ? t("git.scopeUnread") : undefined}>
                      {label} <span data-testid={id === "all" ? "git-graph-count" : undefined}>{count}</span>
                    </button>
                  );
                })}
              </div>
              <GraphRows
                graph={{ ...graph, state: loaded }}
                picks={picks} togglePick={togglePick}
                folders={folders}
                selected={selected}
                preview={plan.state.phase === "planned" ? plan.state.plan : null}
                top={uncommitted} findSlot={findSlot} scope={scope} scopeName={scopeId} openThreadId={openThreadId}
                unpushed={known?.published ? known.unpushed : NOTHING}
                onSelect={select}
                onOpenThread={onOpenThread}
              />
            </>}
            {picks !== null && loaded && (
              <div className="git-foot" data-testid="git-pick-bar">
                {plan.place === "picks" && planCard}
                {(quiet || plan.place !== "picks") && <>
                  <div className="git-buttons">
                    <span>{t("git.pickedCommits", { count: picks.length })}</span>
                    <button type="button" className="primary" disabled={disabled || picks.length === 0 || picks.length > PICK_LIMIT} title={picks.length > PICK_LIMIT ? t("git.pickLimit", { count: PICK_LIMIT }) : undefined}
                      onClick={() => plan.ask("picks", { kind: "cherry_pick", commits: picks }, t("git.pickTitle", { branch: headName(loaded.refs, loaded.head) ?? t("git.thisPlace"), count: picks.length }))}>{t("git.bringIn")}</button>
                    <button type="button" onClick={() => { cancel(); setPicks(null); }}>{t("git.pickEnd")}</button>
                  </div>
                  {picks.length > 0 && <p className="muted">{t("git.pickMoveHint")}</p>}
                </>}
              </div>
            )}
          </div>
          {selected !== null && (
            <CommitDetail
              cwd={cwd}
              commit={selected}
              state={detail}
              marks={commitMarks(selected, distance)}
              previous={loaded && neighborRow(loaded.rows, scope, selected, -1)}
              next={loaded && neighborRow(loaded.rows, scope, selected, 1)}
              foot={loaded && cwd && <>
                {noticeInDetail && notice}
                {plan.place === "commit" && planCard}
                <CommitActionsView key={JSON.stringify([selected, picks])} hidden={!quiet && plan.place === "commit"} cwd={cwd} graph={loaded} history={history} commit={selected} picks={picks ?? []} disabled={disabled} ask={plan.ask} />
              </>}
              onSelect={select}
              onClose={backToList}
            />
          )}
          {selected === null && logOpen && cwd && <OperationLogView log={log} cwd={cwd} busyReason={busyReason} onBack={backToList} />}
        </div>
      </div>
    </aside>
  );
}
