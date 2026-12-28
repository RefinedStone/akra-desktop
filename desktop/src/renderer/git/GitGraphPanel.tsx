// 커밋 그래프 패널이다 (plan 27 G1 – G3). 열린 스레드의 저장소의 커밋을 그래프로 보여 준다. 저장소를 고치는 일은
// 고른 커밋의 작업 단추에서 시작하고 Gateway 의 작업 엔진이 한다 (`GitOperationViews.tsx`).
// 긴 이력은 보이는 줄만 그린다. 끝에 가까워지면 다음 쪽을 읽는다. 줄 높이는 고정이다: 줄마다 그린 선이 위아래 줄과
// 이어져야 한다. 저장소가 바뀌었는지 주기적으로 보고, 바뀌면 보던 자리를 지키며 다시 읽는다. 줄을 고르면 그 커밋의
// 상세를 아래에 보인다. 최대화하면 왼쪽에 ref 목록을 더한다 (plan 27 §7.2). 그래프 위의 상태 띠는 끝나지 않은 git
// 작업, 충돌, 브랜치 없는 HEAD 를 한 줄로 쓴다 (§7.4 의 6). 열린 계획은 결과의 자리를 점선으로 그린다 (§7.4 의 2).
import { type ReactNode, useCallback, useMemo, useState } from "react";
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
import { fullTime, headName, shortSha, unfinishedWork, type GitCommitDetail, type GitRef, type GitRefKind, type GitWorktree } from "./gitGraph";
import { CommitActionsView, OperationLogView, useGitOperationLog } from "./GitOperationViews";
import type { GitOperationPlan } from "./gitOperations";
import { BranchCleanup } from "./BranchCleanup";
import { GraphFilters } from "./GraphFilters";
import { ALL_HISTORY, branchName, filterSummary, type GraphFilter, readGraphView, saveGraphView } from "./graphView";
import { GIT_GRAPH_METHOD } from "./gitGraph";
import { GraphRows } from "./GraphRows";
import { useCommitDetail, useGitGraph, type CommitDetailState } from "./useGitGraph";

function CommitDetailBody({ cwd, commit, detail, onSelect }: { cwd: string | null; commit: string; detail: GitCommitDetail; onSelect(commit: string): void }) {
  const files = useMemo(() => parseGitDiff(detail.diff), [detail.diff]);
  const committer = detail.committerName !== "" && detail.committerName !== detail.authorName ? ` · ${t("git.committedBy", { name: detail.committerName })}` : "";
  return (
    <div className="work-scroll">
      <pre className="git-detail-message" data-testid="git-commit-message">
        {detail.message}
      </pre>
      <p className="muted work-section">
        {detail.authorName}
        {detail.authorEmail && ` <${detail.authorEmail}>`} · {fullTime(detail.authorTime)}
        {committer}
      </p>
      {detail.parents.length > 0 && (
        <p className="muted work-section">
          {t("git.parents")}{" "}
          {detail.parents.map((parent) => (
            <button key={parent} type="button" title={parent} onClick={() => onSelect(parent)} data-testid="git-commit-parent">
              <code>{shortSha(parent)}</code>
            </button>
          ))}
          {detail.parents.length > 1 && ` · ${t("git.firstParent")}`}
        </p>
      )}
      {detail.diffTooLarge && <p className="muted work-section">{t("git.diffTooLarge")}</p>}
      {!detail.diffTooLarge && files.length === 0 && <p className="muted work-section">{t("git.noFiles")}</p>}
      {files.length > 0 && <DiffFileList files={files} {...(cwd && { pictures: commitPictures(window.akra, cwd, commit) })} />}
    </div>
  );
}

function CommitDetail({ cwd, commit, state, actions, onSelect, onClose }: { cwd: string | null; commit: string; state: CommitDetailState; actions: ReactNode; onSelect(commit: string): void; onClose(): void }) {
  return (
    <section className="git-detail" aria-label={t("git.commitDetails")} data-testid="git-commit-detail">
      <div className="work-header">
        <strong>{t("git.commit")}</strong>
        <code title={commit}>{shortSha(commit)}</code>
        <span className="work-actions">
          <button type="button" onClick={() => copyText(commit, t("git.shaCopied"))}>
            {t("git.copySha")}
          </button>
          <DiffStyleToggle />
          <button type="button" onClick={onClose} data-testid="git-commit-close">
            {t("common.close")}
          </button>
        </span>
      </div>
      {actions}
      {(state.phase === "loading" || state.phase === "idle") && <p className="muted work-section">{t("common.loading")}</p>}
      {state.phase === "missing" && <p className="muted work-section">{t("git.commitMissing")}</p>}
      {state.phase === "failed" && (
        <div className="error work-section" data-testid="git-commit-error">
          {state.message}
        </div>
      )}
      {state.phase === "loaded" && <CommitDetailBody key={commit} cwd={cwd} commit={commit} detail={state.detail} onSelect={onSelect} />}
    </section>
  );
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
      {head && <span className="git-ref-item-head">HEAD</span>}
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
  /** "커밋하지 않은 변경" 줄을 누르면 부른다. */
  onOpenChanges(): void;
  onOpenThread(threadId: string): void;
}

const graphViewStorage = () => window.localStorage;

export function GitGraphPanel(props: GitGraphPanelProps) {
  return <RepositoryGraph key={props.cwd} {...props} />;
}

function RepositoryGraph({ request, cwd, maximized, changes, onOpenChanges, onOpenThread }: GitGraphPanelProps) {
  // 스레드 목록의 폴더들이다. 작업 트리의 커밋에 스레드 배지를 붙이는 데 쓴다. 패널이 열려 있을 때만 구독한다.
  const folders = useDesktopStore((state) => state.folders);
  const [filter, setFilter] = useState(() => readGraphView(cwd, graphViewStorage));
  const applyFilter = (value: GraphFilter) => { if (cwd) saveGraphView(cwd, value, graphViewStorage); setFilter(value); };
  // 필터를 폼 밖에서 지우면 폼도 새로 그린다.
  const [cleared, setCleared] = useState(0);
  const applied = filterSummary(filter);
  const filteredRead = useCallback<GatewayRequest>((method, params) => request(method, method === GIT_GRAPH_METHOD && filter !== ALL_HISTORY && typeof params === "object" && params !== null ? { ...params, filter } : params), [request, filter]);
  const graph = useGitGraph(filteredRead, cwd);
  const { state, reload } = graph;
  const [selection, setSelection] = useState<{ cwd: string; commit: string } | null>(null);
  // 다른 폴더의 선택은 쓰지 않는다. sha 는 저장소마다 뜻이 다르다.
  const selected = selection !== null && selection.cwd === cwd && (!filter.hide || (state.phase === "loaded" && state.rows.some(row => row.id === selection.commit))) ? selection.commit : null;
  const select = useCallback((commit: string) => cwd && setSelection({ cwd, commit }), [cwd]);
  useViewingLocation("graph", cwd && selected ? { kind: "commit", cwd, commit: selected } : null);
  // 답변의 `akra:commit` 버튼이다. 짧은 sha 는 읽은 줄에서 찾는다. Gateway 의 상세 조회는 전체 sha 만 받으므로,
  // 읽지 않은 커밋은 전체 sha 일 때만 연다.
  usePendingReference("commit", state.phase === "loaded", ({ sha }) => {
    const row = state.phase === "loaded" ? state.rows.find((item) => item.id.startsWith(sha)) : undefined;
    if (row) select(row.id);
    else if (sha.length === 40 || sha.length === 64) select(sha);
    else toast(t("git.shaNotListed", { sha }));
  });
  const [picksByFolder, setPicks] = useState<{ cwd: string | null; ids: readonly string[] }>({ cwd, ids: [] });
  const picks = picksByFolder.cwd === cwd ? picksByFolder.ids : [];
  const togglePick = (id: string) => setPicks((prior) => { const ids = prior.cwd === cwd ? prior.ids : []; return { cwd, ids: ids.includes(id) ? ids.filter((c) => c !== id) : [...ids, id] }; });
  const detail = useCommitDetail(request, cwd, selected);
  const [preview, setPreview] = useState<GitOperationPlan | null>(null);
  const [cleaning, setCleaning] = useState(false);
  // 저장소가 아닌 폴더의 일지는 읽지 않는다. Gateway 는 일지를 읽을 때 그 폴더의 runtime 디렉터리를 만든다.
  const repositoryCwd = state.phase === "loaded" && state.repository ? cwd : null;
  const log = useGitOperationLog(request, repositoryCwd, graph.refresh);
  const turnRunning = useTurnInWorktree(cwd, state.phase === "loaded" ? state.worktrees : null);
  const busyReason = turnRunning ? t("git.turnRunning") : null;
  const current = state.phase === "loaded" ? headName(state.refs, state.head) : null;
  const unfinished = state.phase === "loaded" ? unfinishedWork(graph.progress, state.refs, state.head) : [];
  // 첫 커밋 전에도 보인다. 커밋이 있으면 줄 목록의 맨 위에 둔다.
  const uncommitted = state.phase === "loaded" && state.repository && changes !== null && changes > 0 && (
    <button type="button" className="git-uncommitted" onClick={onOpenChanges} data-testid="git-graph-uncommitted">
      {t("git.uncommitted", { count: changes })}
    </button>
  );
  return (
    <aside className="work-panel git-graph-panel" data-testid="git-graph-panel">
      <div className="work-header">
        <strong>{t("git.graph")}</strong>
        {current && (
          <span className="muted" data-testid="git-graph-head">
            {current}
          </span>
        )}
        {state.phase === "loaded" && state.repository && (
          <span className="muted" data-testid="git-graph-count">
            {state.next !== null ? t("git.commitsRead", { count: state.rows.length }) : t("git.commitCount", { count: state.rows.length })}
          </span>
        )}
        <span className="work-actions">
          {state.phase === "loaded" && state.repository && <button type="button" onClick={() => setCleaning(true)} title={t("git.cleanupHint")}>{t("git.cleanup")}</button>}
          <button type="button" onClick={reload} disabled={state.phase === "idle" || state.phase === "loading"} data-testid="git-graph-refresh">
            {state.phase === "loading" ? t("common.loading") : t("common.refresh")}
          </button>
        </span>
      </div>
      {cwd && cleaning && <BranchCleanup cwd={cwd} close={() => setCleaning(false)} onDeleted={graph.refresh} />}
      {cwd && <GraphFilters key={cleared} cwd={cwd} applied={filter} refs={state.phase === "loaded" ? state.refs : []} apply={applyFilter} />}
      {applied && (
        <div className="git-filter-strip" role="status" data-testid="git-filter-strip">
          <span title={applied}>{t("git.filterIs", { filter: applied })}</span>
          <button type="button" onClick={() => { applyFilter(ALL_HISTORY); setCleared(cleared + 1); }}>{t("git.clearFilter")}</button>
        </div>
      )}
      {unfinished.length > 0 && (
        <div className="git-status-strip" role="status" data-testid="git-status-strip">
          {unfinished.join(" · ")}
        </div>
      )}
      {state.phase === "idle" && <p className="muted work-section">{t("git.graphIntro")}</p>}
      {state.phase === "failed" && (
        <div className="error work-section" data-testid="git-graph-error">
          {filter.branch.kind === "branch" && <p>{t("git.filterFailed", { branch: branchName(filter.branch.name) })}</p>}
          {state.message.startsWith("the working folder does not exist") ? t("git.noFolder") : state.message}
        </div>
      )}
      {/* 좁은 패널과 최대화가 같은 틀을 쓴다. 최대화를 바꿔도 그래프의 스크롤과 찾기가 남는다. */}
      <div className="git-graph-columns">
        {maximized && state.phase === "loaded" && state.repository && <RefList refs={state.refs} worktrees={state.worktrees} selected={selected} onSelect={select} />}
        <div className="git-graph-main">
          {repositoryCwd !== null && <OperationLogView request={request} log={log} cwd={repositoryCwd} busyReason={busyReason} />}
          {state.phase === "loaded" && !state.repository && <p className="muted work-section">{t("git.notRepositoryHere")}</p>}
          {state.phase === "loaded" && state.repository && state.rows.length === 0 && (
            <>
              {uncommitted}
              <p className="muted work-section">{applied ? t("git.noMatch") : t("git.noCommits")}</p>
            </>
          )}
          {state.phase === "loaded" && state.repository && state.rows.length > 0 && (
            <GraphRows
              graph={{ ...graph, state }}
              picks={picks} togglePick={togglePick}
              folders={folders}
              selected={selected}
              preview={preview}
              top={uncommitted}
              onSelect={select}
              onOpenThread={onOpenThread}
            />
          )}
          {selected !== null && (
            <CommitDetail
              cwd={cwd}
              commit={selected}
              state={detail}
              actions={state.phase === "loaded" && cwd && <CommitActionsView key={JSON.stringify([cwd, selected, picks])} picks={picks} request={request} cwd={cwd} commit={selected} refs={state.refs} head={state.head} worktrees={state.worktrees} busyReason={busyReason} log={log} onPreview={setPreview} />}
              onSelect={select}
              onClose={() => setSelection(null)}
            />
          )}
        </div>
      </div>
    </aside>
  );
}
