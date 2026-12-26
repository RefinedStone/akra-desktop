// 열린 스레드 cwd 의 작업 트리 변경이다 (R1). main 이 git 으로 바뀐 파일 목록을 읽고, 파일 diff 는 펼칠 때 하나씩
// 읽는다. 목록은 스레드를 열 때와 턴이 끝날 때 읽는다. 위 막대의 변경 줄 수와 오른쪽 `변경` 패널이 함께 쓴다 (R10).
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { create } from "zustand";

import type { GitChangedFile, GitDiffSource, GitStatusResult } from "../../shared/bridge";
import { MAX_DESKTOP_AGENT_REVIEW_ITEMS, type DesktopAgentReviewItem } from "../../shared/desktopAgent";
import { registerReviewNavigation, type ReviewLineControl } from "../agentUi/desktopAgentReview";
import { folderName } from "../sidebar/threadStatus";
import { Icon } from "../design/icons";
import { MenuItem, PopMenu } from "../design/PopMenu";
import { openAkraReference, usePendingReference } from "../session/akraReferences";
import { isRemoteExecution } from "../session/akraExecution";
import { useDesktopStore } from "../session/desktopStore";
import { showsLocalConversation, useLocalStore } from "../session/localConversation";
import { openTerminal, toast, useUiStore } from "../session/uiStore";
import { addToDraft } from "./addToDraft";
import { type ActionLock, BranchCommits, type BranchState } from "./BranchCommits";
import { type ChangedLine, excerpt, useChangeSearch } from "./changeSearch";
import { CommitForm, useCommitRunning } from "./CommitForm";
import { DiffCounts } from "./DiffView";
import { setDiffStyle, useDiffStyle } from "./diffStyle";
import { GitHubHandoff } from "./GitHubHandoff";
import { deliveryProgress } from "./deliveryProgress";
import { appendText } from "./quote";
import type { ThreadVerification } from "./threadVerification";
import { isConflictStatus } from "../../shared/gitChange";
import { NewBranch } from "./NewBranch";
import { returnToBase, useReturnBase } from "./returnToBase";
import { useTurnInWorktree } from "../session/turnInWorktree";
import { ReviewFolders } from "./ReviewFolders";
import { useUnreadOnly } from "./unreadOnly";
import { useReviewedFiles } from "./useReviewedFiles";
import { ChangedFile, type GitAccess } from "./WorkingTreeFile";
import { filterChangedFiles, withoutReviewed } from "./workingTreeNavigation";

type Comparison = Exclude<GitDiffSource, "untracked" | "worktree_file">;
const COMPARISONS: readonly { readonly id: Comparison; readonly label: string; readonly title: string }[] = [
  { id: "head_worktree", label: "모든 변경", title: "HEAD ↔ 작업 트리" },
  { id: "head_index", label: "스테이지한 변경만", title: "HEAD ↔ 스테이지" },
  { id: "index_worktree", label: "스테이지 안 한 변경만", title: "스테이지 ↔ 작업 트리" },
];
/** 변경 패널의 보기 설정이다. 새로 고쳐도 남는다. */
interface ReviewView { readonly source: Comparison; readonly wrap: boolean }

type PanelState = { phase: "idle" } | { phase: "loading" } | { phase: "failed"; message: string }
  | { phase: "loaded"; cwd: string; result: GitStatusResult;
    /** 목록을 읽은 차례이다. 바뀌면 펼친 파일의 내용도 다시 읽는다. */ revision: number;
    /** 다시 읽는 중이다. 새 목록이 올 때까지 앞의 목록을 둔다. */ rereading?: boolean };

export interface WorkingTree {
  /** 보는 폴더이다. */
  cwd: string | null;
  /** 대화의 작업 폴더이다. 새 스레드 화면에서는 고른 폴더이다. 커널, 검토 의견, 병합 뒤 정리는 이 폴더에만 묶인다. */
  own: string | null;
  panel: PanelState;
  /** 브랜치의 커밋과 PR 이다. 작업 트리 목록과 같은 때에 읽는다. */
  branch: BranchState;
  review: ReturnType<typeof useReviewedFiles>;
  /** PR 도 다시 물을 때마다 늘어난다. 파일 동작 뒤와 저절로 읽을 때에는 늘지 않는다. */
  generation: number;
  /** 다시 읽는다. `fresh` 가 false 이면 잠깐 저장해 둔 PR 을 쓴다 (파일 동작 뒤). 기본은 PR 도 다시 묻는다. */
  refresh(fresh?: boolean): void;
}

/** CI 가 도는 동안 PR 을 다시 읽는 간격이다. */
const CHECKS_RECHECK_MS = 60_000;
/** 창을 자주 오가도 이보다 자주 읽지 않는다. */
const FOCUS_RECHECK_MS = 15_000;

/** 열린 스레드의 폴더나 새 스레드 화면에서 고른 폴더의 작업 트리를 읽는다. 폴더가 바뀔 때와 턴이 끝날 때 다시 읽는다. */
export function useWorkingTree(git: GitAccess, localOnly = false): WorkingTree {
  // The local store keeps its last transcript while another view owns the screen.
  const inThread = useUiStore(showsLocalConversation);
  const useStore = useLocalStore();
  // 새 스레드 화면이다. 저장소의 마지막 대화는 화면에 없다.
  const home = useUiStore(({ view, homeCwd }) => view === "home" ? homeCwd : null);
  const threadCwd = useStore(state => inThread && state.transcript?.threadId === state.openThreadId
    && !isRemoteExecution(state.transcript?.execution) ? state.transcript?.cwd ?? null : null);
  const own = home ?? threadCwd;
  const chosen = useUiStore(state => state.reviewFolder);
  const other = useStore(state => !home && chosen?.threadId === state.openThreadId ? chosen?.folder ?? null : null);
  const cwd = own && (other ?? own);
  const reviewScope = useStore((state) => JSON.stringify(home ? [state.connection?.endpoint, null, home]
    : [state.connection?.endpoint, state.transcript?.threadId, other ?? state.transcript?.cwd]));
  const [panel, setPanel] = useState<PanelState>({ phase: "idle" });
  const [branch, setBranch] = useState<BranchState>({ phase: "idle" });
  // 고른 폴더가 저장소의 하위 폴더여도, 저장소의 다른 폴더에서 도는 턴이 그 변경을 바꾼다.
  const turnAtHome = useTurnInWorktree(home, home ? [{ path: branch.phase === "loaded" && branch.summary.ok ? branch.summary.root ?? home : home }] : null);
  const threadTurn = useStore((state) => state.transcript?.turns.at(-1)?.status ?? null);
  const lastTurnStatus = home ? turnAtHome ? "inProgress" : null : threadTurn;
  /** 늦게 끝난 이전 요청이 새 결과를 덮지 않게 한다. */
  const requestCounter = useRef(0);
  /** 저절로도 읽는다. 먼저 시작해서 늦게 끝난 읽기가 나중에 시작한 읽기를 덮지 않게 한다. */
  const reads = useRef({ started: 0, files: 0, branch: 0 });
  const startRead = (kind: "files" | "branch") => {
    const read = ++reads.current.started;
    return () => read >= reads.current[kind] && !!(reads.current[kind] = read);
  };
  /** 창으로 돌아온 뒤에 아직 읽지 않았다. 먼저 시작한 읽기가 그 사이에 끝나도 읽는다. */
  const returnUnread = useRef(false);
  const activeFolder = useRef(cwd);
  const revisions = useRef(0);
  const showFiles = (folder: string, result: GitStatusResult) => setPanel({ phase: "loaded", cwd: folder, result, revision: ++revisions.current });
  const [generation, setGeneration] = useState(0);
  const reviewStatus = useMemo(() => panel.phase === "loaded" && panel.cwd === cwd && panel.result.ok
    ? { cwd: panel.cwd, files: panel.result.files, truncated: panel.result.truncated, generation: panel.revision } : null, [panel, cwd]);
  const review = useReviewedFiles(reviewScope, reviewStatus, git);

  const refresh = (target: string, fresh: boolean) => {
    // A file action may finish after its panel has been replaced.
    if (target !== activeFolder.current) return;
    const request = ++requestCounter.current;
    // 파일 동작마다 읽는다. 목록을 지우면 펼친 파일과 보던 자리를 잃는다.
    setPanel((previous) => (previous.phase === "loaded" && previous.cwd === target && previous.result.ok ? { ...previous, rereading: true } : { phase: "loading" }));
    if (fresh) setGeneration((previous) => previous + 1);
    const latestFiles = startRead("files"), latestBranch = startRead("branch");
    git.gitStatus(target, localOnly).then(
      (result) => {
        if (request === requestCounter.current && latestFiles()) showFiles(target, result);
      },
      (error: unknown) => {
        if (request === requestCounter.current && latestFiles()) {
          setPanel({ phase: "failed", message: error instanceof Error ? error.message : String(error) });
        }
      },
    );
    // PR 을 읽는 gh 는 느릴 수 있다. 그동안 이전 커밋 목록을 그대로 보여 준다.
    setBranch((previous) => (previous.phase === "loaded" ? previous : { phase: "loading" }));
    git.gitBranchSummary(target, fresh, localOnly).then(
      (summary) => {
        if (request === requestCounter.current && latestBranch()) setBranch({ phase: "loaded", summary });
      },
      (error: unknown) => {
        if (request === requestCounter.current && latestBranch()) {
          setBranch({ phase: "failed", message: error instanceof Error ? error.message : String(error) });
        }
      },
    );
  };

  // 다른 폴더의 스레드로 바뀌면 이전 결과를 버리고 새 폴더를 읽는다.
  useLayoutEffect(() => {
    activeFolder.current = cwd;
    requestCounter.current += 1;
    reads.current.files = reads.current.branch = ++reads.current.started; // 앞의 폴더에서 시작한 읽기를 버린다.
    setPanel({ phase: "idle" });
    setBranch({ phase: "idle" });
    if (cwd) {
      refresh(cwd, false);
    }
  }, [cwd, localOnly]); // 폴더나 검토의 원격 조회 범위가 바뀌면 읽는다.

  // 병합, CI, 편집기, 터미널은 앱 밖에서 끝난다. 창으로 돌아올 때와 CI 를 기다리는 동안에 조용히 다시 읽는다. 저절로 읽은 것이
  // 실패하면 보이던 것을 그대로 둔다. 턴이 도는 동안은 턴의 끝을 기다린다.
  const pullRequest = branch.phase === "loaded" && branch.summary.ok ? branch.summary.pullRequest : null;
  const turnRunning = lastTurnStatus === "inProgress";
  const awaitingChecks = pullRequest?.state === "OPEN" && !pullRequest.conflict && !pullRequest.withoutChecks && (pullRequest.checks ?? "PENDING") === "PENDING";
  useEffect(() => {
    if (!cwd || localOnly || turnRunning) return;
    let readAt = Date.now(), returned: number | undefined;
    const recheck = () => {
      readAt = Date.now();
      const latestFiles = startRead("files"), latestBranch = startRead("branch");
      git.gitStatus(cwd, false).then((result) => {
        if (result.ok && latestFiles()) showFiles(cwd, result);
      }, () => undefined);
      git.gitBranchSummary(cwd, true).then((summary) => {
        if (summary.ok && latestBranch()) setBranch({ phase: "loaded", summary });
      }, () => undefined);
    };
    // 방금 읽었으면 남은 시간 뒤에 한 번 읽는다. 버리면 그 사이의 병합을 다음에 돌아올 때까지 모른다.
    const onFocus = () => {
      returnUnread.current = true;
      returned ??= window.setTimeout(() => { returned = undefined; returnUnread.current = false; recheck(); }, Math.max(0, FOCUS_RECHECK_MS - (Date.now() - readAt)));
    };
    if (returnUnread.current) onFocus();
    window.addEventListener("focus", onFocus);
    const timer = awaitingChecks ? window.setInterval(() => { if (!document.hidden) recheck(); }, CHECKS_RECHECK_MS) : undefined;
    return () => { window.removeEventListener("focus", onFocus); window.clearTimeout(returned); window.clearInterval(timer); };
  }, [cwd, localOnly, turnRunning, awaitingChecks]);

  // 턴이 끝나면 에이전트가 바꾼 파일을 반영해 다시 읽는다.
  const previousStatus = useRef(lastTurnStatus);
  useEffect(() => {
    const finished = previousStatus.current === "inProgress" && lastTurnStatus !== "inProgress";
    previousStatus.current = lastTurnStatus;
    // 에이전트가 턴 안에서 push 하거나 PR 을 만들었을 수 있다. PR 도 다시 묻는다.
    if (finished && cwd) {
      refresh(cwd, true);
    }
  }, [lastTurnStatus]); // 턴 상태가 바뀔 때만 본다.

  return { cwd, own, panel: panel.phase === "loaded" && panel.cwd !== cwd ? { phase: "idle" } : panel,
    branch, review, generation, refresh: (fresh = true) => cwd && refresh(cwd, fresh) };
}

/** 줄 수를 아는 파일의 더한 줄과 지운 줄의 합이다. 아직 읽지 못했으면 null 이다. */
export function workingTreeCounts(tree: WorkingTree): { branch: string | null; added: number; removed: number } | null {
  if (tree.panel.phase !== "loaded" || !tree.panel.result.ok) return null;
  const { branch, files } = tree.panel.result;
  return { branch, added: files.reduce((sum, file) => sum + (file.added ?? 0), 0), removed: files.reduce((sum, file) => sum + (file.removed ?? 0), 0) };
}

/** 비교 기준, diff 모양, 새로 고침이다. 한 번 고르고 오래 두는 것만 있다. */
function ViewMenu({ view, onView, loading, onCollapse, onRefresh }: {
  view: ReviewView; onView(view: ReviewView): void; loading: boolean; onCollapse(): void; onRefresh(): void;
}) {
  const style = useDiffStyle();
  return (
    <PopMenu name="보기 설정" icon="sliders" testId="review-view-menu">{(close) => <>
      <h4>비교</h4>
      {COMPARISONS.map(({ id, label, title }) => <MenuItem key={id} on={view.source === id} testId={`compare-${id}`} onClick={() => { onView({ ...view, source: id }); close(); }}>
        {label}<span className="menu-hint">{title}</span>
      </MenuItem>)}
      <h4>모양</h4>
      <MenuItem on={style === "split"} testId="diff-style-toggle" onClick={() => setDiffStyle(style === "split" ? "unified" : "split")}>좌우로 보기</MenuItem>
      <MenuItem on={view.wrap} testId="diff-wrap-toggle" onClick={() => onView({ ...view, wrap: !view.wrap })}>긴 줄 바꾸기</MenuItem>
      <hr />
      <MenuItem icon="chevronRight" testId="review-collapse-all" onClick={() => { close(); onCollapse(); }}>파일 모두 접기</MenuItem>
      <MenuItem icon="refresh" disabled={loading} testId="review-refresh" onClick={() => { close(); onRefresh(); }}>{loading ? "읽는 중…" : "새로 고침"}</MenuItem>
    </>}</PopMenu>
  );
}

/** 화면에 두는 찾은 줄의 수이다. Enter 는 그 뒤의 줄에도 간다. */
const FOUND_SHOWN = 200;

/** 바뀐 줄에서 찾은 곳이다. 파일을 하나씩 펼치지 않고 어디에 있는지 본다. */
function FoundLines({ lines, at, query, truncated, error, onPick }: {
  lines: readonly ChangedLine[]; at: number; query: string; truncated: boolean; error: string | null; onPick(index: number): void;
}) {
  const list = useRef<HTMLUListElement>(null);
  useEffect(() => { list.current?.querySelector("[aria-current]")?.scrollIntoView({ block: "nearest" }); }, [at]);
  if (error) return <p className="error diff-hint" role="alert">바뀐 줄에서 찾지 못했습니다. {error}</p>;
  if (lines.length === 0) return null;
  return <section className="found-lines" aria-label="바뀐 줄에서 찾은 곳" data-testid="found-lines">
    <p className="muted" role="status">
      {at >= 0 && `${at + 1}/`}{lines.length}줄 · 파일 {new Set(lines.map(({ path }) => path)).size}개{truncated && " · 변경이 커서 일부에서만 찾았습니다"}
    </p>
    <ul ref={list}>{lines.slice(0, FOUND_SHOWN).map((line, index) => {
      const { before, hit, after } = excerpt(line.text, query), name = `${line.path.slice(line.path.lastIndexOf("/") + 1)}:${line.line}`;
      return <li key={`${line.side}:${line.path}:${line.line}`}>
        <button type="button" className="found-line" title={`${line.path}:${line.line}`} aria-current={index === at || undefined} onClick={() => onPick(index)}>
          <span className="found-place">{name}</span>
          <span className={line.side === "old" ? "diff-count-del" : "diff-count-add"} aria-label={line.side === "old" ? "지운 줄" : "더한 줄"}>{line.side === "old" ? "−" : "+"}</span>
          <code>{before}<mark>{hit}</mark>{after}</code>
        </button>
      </li>;
    })}</ul>
  </section>;
}

function WorkingTreeFiles({ files, revision, cwd, git, lock, review, view, collapses, onSource, onChanged }: {
  files: GitChangedFile[]; revision: number; cwd: string; git: GitAccess; lock: ActionLock; review: WorkingTree["review"];
  view: ReviewView; /** "파일 모두 접기" 를 누른 수이다. */ collapses: number; onSource(source: Comparison): void; onChanged(): void;
}) {
  const { source } = view;
  const [unreadOnly, setUnreadOnly] = useUnreadOnly();
  const [query, setQuery] = useState("");
  const [opened, setOpened] = useState<Set<string>>(new Set());
  const collapsed = useRef(collapses);
  useEffect(() => {
    if (collapsed.current === collapses) return;
    collapsed.current = collapses;
    setOpened(new Set());
  }, [collapses]);
  const search = useChangeSearch(git, cwd, source, revision, query);
  const [foundAt, setFoundAt] = useState(-1);
  const [localReads, setLocalReads] = useState<Set<string>>(new Set());
  const [selected, setSelected] = useState<string | null>(null);
  const list = useRef<HTMLDivElement>(null);
  const controls = useRef(new Map<string, ReviewLineControl>());
  const pendingLine = useRef<Omit<ChangedLine, "text"> & { source: Comparison; /** 찾은 줄이다. 표시만 한다. */ found: boolean } | null>(null);
  const revealLine = useCallback((path: string, control: ReviewLineControl) => {
    const pending = pendingLine.current;
    if (pending?.path !== path) return;
    pendingLine.current = null;
    if (!(pending.found ? control.show(pending.side, pending.line) : control.go(pending.side, pending.line))) toast("변경 후 원문에서 해당 줄을 확인할 수 없습니다.");
  }, []);
  const issued = useRef(new Map<string, { path: string; version: symbol; snapshotId: string | undefined }>());
  const version = useMemo(() => Symbol(), [cwd, files, query, source, unreadOnly, search.lines]);
  const matching = filterChangedFiles(files, query, useMemo(() => new Set(search.lines.map(({ path }) => path)), [search.lines]));
  const visible = unreadOnly ? withoutReviewed(matching, review.reviewed, opened) : matching;
  // 목록에 파일로 나오지 않는 큰 새 폴더와, 본 파일을 뺀 목록에 없는 파일의 줄은 보이지 않는다.
  const found = useMemo(() => { const shown = new Set(visible.map(({ path }) => path)); return search.lines.filter(({ path }) => shown.has(path)); },
    [search.lines, files, unreadOnly, review.reviewed, opened]);
  const navigable = visible.filter((file) => !file.directory);
  const setLineControl = useCallback((path: string, control: ReviewLineControl | null) => {
    if (control) {
      controls.current.set(path, control);
      revealLine(path, control);
    } else controls.current.delete(path);
  }, [revealLine]);
  useLayoutEffect(() => {
    const pending = pendingLine.current;
    if (pending && (source !== pending.source || !opened.has(pending.path) || selected !== pending.path)) {
      pendingLine.current = null;
    }
  }, [opened, selected, source]);
  const findRow = (path: string) => Array.from(list.current?.querySelectorAll<HTMLElement>("[data-git-path]") ?? [])
    .find((item) => item.dataset.gitPath === path);

  useLayoutEffect(() => registerReviewNavigation((request) => {
    if (!list.current?.checkVisibility({ visibilityProperty: true })) return { status: "stale" };
    if (lock.busy) return { status: "busy" };
    if (request.method === "review/read") {
      issued.current.clear();
      const items: DesktopAgentReviewItem[] = navigable.slice(0, MAX_DESKTOP_AGENT_REVIEW_ITEMS).map(({ path }) => {
        const item_id = window.crypto.randomUUID();
        const lineControl = opened.has(path) ? controls.current.get(path) : undefined;
        issued.current.set(item_id, { path, version, snapshotId: lineControl?.snapshotId });
        return { item_id, line: lineControl?.currentLine ?? null,
          status: selected === path ? "selected" : opened.has(path) ? "open" : "closed" };
      });
      return { status: "review", items };
    }
    const target = issued.current.get(request.targetId);
    if (!target || target.version !== version) return { status: "stale" };
    const { path, snapshotId } = target;
    const row = findRow(path);
    if (!row?.checkVisibility({ visibilityProperty: true })) return { status: "stale" };
    const lineControl = opened.has(path) ? controls.current.get(path) : undefined;
    if (lineControl?.snapshotId !== snapshotId) return { status: "stale" };
    const { navigation } = request;
    let line = lineControl?.currentLine ?? null;
    if (navigation.kind === "line") {
      if (!lineControl) return { status: "needs_user" };
      if (!lineControl.go(navigation.side, navigation.line)) return { status: "denied" };
      line = navigation.line;
    } else {
      if (navigation.kind === "open" && !opened.has(path)) {
        flushSync(() => {
          setLocalReads((previous) => new Set(previous).add(path));
          setOpened((previous) => new Set(previous).add(path));
        });
      }
      row.scrollIntoView({ block: "nearest" });
      row.querySelector("summary")?.focus();
    }
    flushSync(() => setSelected(path));
    return { status: "review_item", item: { item_id: request.targetId, line, status: "selected" } };
  }));
  const setOpen = (path: string, open: boolean) => setOpened((previous) => {
    if (previous.has(path) === open) return previous;
    const next = new Set(previous);
    if (open) next.add(path); else next.delete(path);
    return next;
  });
  const toggleReviewed = (path: string, content: string | null, read: number) => {
    const marking = !review.reviewed.has(path);
    if (marking && !content) { toast("지금 내용을 읽지 못해서 본 것으로 표시하지 않았습니다."); return; }
    review.toggle(path, content, read);
    if (!marking) return;
    // 본 파일은 접는다. 목록에서 빠지면 그 자리의 다음 파일로 간다.
    const index = navigable.findIndex((file) => file.path === path);
    const beside = navigable[index + 1] ?? navigable[index - 1];
    setOpen(path, false);
    requestAnimationFrame(() => {
      const row = findRow(unreadOnly && beside ? beside.path : path);
      row?.scrollIntoView({ block: "nearest" });
      if (unreadOnly) row?.querySelector("summary")?.focus();
    });
  };
  const move = (step: number) => {
    const current = navigable.findIndex((file) => file.path === selected);
    const next = navigable[current < 0 ? (step > 0 ? 0 : navigable.length - 1) : current + step];
    if (!next) return;
    setSelected(next.path);
    setOpened(new Set([next.path]));
    requestAnimationFrame(() => {
      const element = findRow(next.path);
      element?.scrollIntoView({ block: "nearest" });
      element?.querySelector("summary")?.focus();
    });
  };
  const goToFound = (index: number) => {
    const at = (index + found.length) % found.length, { path, side, line } = found[at]!;
    setFoundAt(at);
    pendingLine.current = { path, side, line, source, found: true };
    setSelected(path);
    setOpened((previous) => previous.has(path) ? previous : new Set(previous).add(path));
    const control = controls.current.get(path);
    if (control) revealLine(path, control);
  };
  usePendingReference("review", true, ({ path, line }) => {
    pendingLine.current = null;
    if (!files.some((file) => file.path === path && !file.directory)) { toast(`변경 목록에 없는 파일입니다: ${path}`); return; }
    pendingLine.current = line ? { path, line, side: "new", source: "head_worktree", found: false } : null;
    setQuery("");
    onSource("head_worktree");
    setSelected(path);
    setOpened((previous) => new Set(previous).add(path));
    const control = source === "head_worktree" ? controls.current.get(path) : undefined;
    if (control) revealLine(path, control);
    if (!line || !control) requestAnimationFrame(() => findRow(path)?.scrollIntoView({ block: "start" }));
  });
  return <>
    <div className={found.length > 0 ? "review-search found" : "review-search"}>
    <div className="review-row">
      <input aria-label="변경 파일과 바뀐 줄 찾기" placeholder="파일과 바뀐 줄 찾기" title={found.length > 0 ? "Enter 다음 줄 · Shift+Enter 이전 줄" : "Enter 다음 파일 · Shift+Enter 이전 파일"}
        value={query} onChange={(event) => { setQuery(event.target.value); setSelected(null); setFoundAt(-1); }}
        onKeyDown={(event) => { if (event.key !== "Enter" || event.nativeEvent.isComposing) return;
          event.preventDefault();
          if (found.length > 0) goToFound(event.shiftKey ? Math.max(foundAt, 0) - 1 : foundAt + 1); else move(event.shiftKey ? -1 : 1); }} />
      <button type="button" className={unreadOnly ? "chip-button selected" : "chip-button"} aria-pressed={unreadOnly} data-testid="review-unread-only"
        onClick={() => setUnreadOnly(!unreadOnly)}>{unreadOnly && <Icon name="check" size={11} />}안 본 파일만</button>
    </div>
    <FoundLines lines={found} at={foundAt} query={query.trim()} truncated={search.truncated} error={search.error} onPick={goToFound} />
    </div>
    {visible.length === 0 && <p className="muted diff-hint" role="status" data-testid="review-no-match">
      {search.reading ? "바뀐 줄에서 찾는 중…" : matching.length === 0 ? "맞는 파일이나 바뀐 줄이 없습니다." : query.trim() ? "맞는 파일은 모두 보았습니다." : "모두 보았습니다."}
    </p>}
    <div className="working-tree-files diff-file-list" ref={list}>
      {visible.map((file) => <div key={file.untracked + ":" + file.path} data-git-path={file.path}>
        <ChangedFile cwd={cwd} file={file} revision={revision} git={git} lock={lock} onChanged={onChanged} localOnly={localReads.has(file.path)} onLineControl={setLineControl}
          open={opened.has(file.path)} source={source} wrap={view.wrap} reviewed={review.reviewed.has(file.path)}
          onToggleReviewed={(content, read) => toggleReviewed(file.path, content, read)}
          onOpenChange={(open) => { if (open) setSelected(file.path); setOpen(file.path, open); }} />
      </div>)}
    </div>
  </>;
}

/** 폴더마다 지금 하는 일의 이름이다. 짧은 일은 이름이 없어서 빈 글이다. push 하는 동안 다른 탭이나 대화에 다녀와도 남는다. */
const useActing = create<Readonly<Record<string, string | undefined>>>(() => ({}));

export function WorkingTreePanel({ tree, git, onOpenUrl, children, verification, onVerify }: {
  tree: WorkingTree; git: GitAccess; onOpenUrl(url: string): void; children?: React.ReactNode;
  verification?: ThreadVerification;
  onVerify?(): void;
}) {
  const { cwd, own, panel } = tree;
  const [reviewView, setReviewView] = useState<ReviewView>({ source: "head_worktree", wrap: false });
  const [collapses, setCollapses] = useState(0);
  const running = useActing((all) => all[cwd ?? ""]);
  const setBusy = (acting: boolean, name = "") => useActing.setState({ [cwd ?? ""]: acting ? name : undefined });
  const busy = useCommitRunning(cwd) || running !== undefined;
  const lock: ActionLock = { busy, running, setBusy };
  const section = useRef<HTMLElement>(null);
  const returnTo = useReturnBase(tree);
  const view = useUiStore(state => state.view);
  const navigationRevision = useUiStore(state => state.navigationRevision);
  const threadId = useDesktopStore(state => state.transcript?.threadId === state.openThreadId &&
    !isRemoteExecution(state.transcript?.execution) && state.transcript?.cwd === cwd ? state.openThreadId : null);
  if (!cwd || !own) {
    return <p className="muted empty" role="status" data-testid="review-no-workspace">
      {view === "remote" ? "이 대화의 변경 파일을 조회할 수 없습니다. 이 PC의 변경을 보려면 프로젝트에서 대화를 여세요."
        : "프로젝트에서 대화를 열거나 새 스레드의 폴더를 고르면 이 PC의 해당 작업 폴더 변경을 볼 수 있습니다."}
    </p>;
  }
  const result = panel.phase === "loaded" ? panel.result : null;
  const failure = panel.phase === "failed" ? panel.message : result && !result.ok ? result.message : null;
  const files = result?.ok ? result.files : null;
  const reading = panel.phase === "loading" || (panel.phase === "loaded" && panel.rereading === true);
  const counts = workingTreeCounts(tree);
  const progress = deliveryProgress(tree);
  const next = progress?.next;
  const unreviewed = files?.find(file => !file.directory && !tree.review.reviewed.has(file.path));
  const focusPublish = (kind: "branch" | "commit" | "push" | "pr" | "receive") => section.current?.querySelector<HTMLElement>(`[data-delivery-action="${kind}"]`)?.focus();
  const prUrl = progress?.pr?.url;
  const headOid = progress?.pr?.headOid;
  const conflicted = files?.some(file => isConflictStatus(file.status)) ?? false;
  const canHandOff = view === "thread" && threadId && prUrl && headOid && progress?.pr?.state === "OPEN";
  const summary = tree.branch.phase === "loaded" && tree.branch.summary.ok ? tree.branch.summary : null;
  const goBack = (base: NonNullable<typeof returnTo>, from: string, oid: string) => {
    setBusy(true, "돌아가기");
    returnToBase(git, cwd, from, oid, base)
      .then(toast, (error: unknown) => toast(`돌아가기 실패: ${error instanceof Error ? error.message : String(error)}`))
      .finally(() => { setBusy(false); tree.refresh(); });
  };
  let nextAction = null;
  if (progress && !next && returnTo && summary?.branch && summary.headOid) {
    const { branch, headOid: oid } = summary;
    nextAction = <button type="button" className="button" disabled={busy} title={`origin 에서 새 커밋을 가져온 뒤에 갑니다. ${branch} 브랜치는 남습니다.`}
      onClick={() => goBack(returnTo, branch, oid)}>{running === "돌아가기" ? "돌아가는 중…" : `최신 ${returnTo.name} 브랜치로 돌아가기`}</button>;
  } else if (conflicted) {
    nextAction = <button type="button" className="button" onClick={() => openTerminal(cwd)}>충돌을 정리할 터미널 열기</button>;
  } else if (next?.id === "review" && unreviewed) {
    nextAction = <button type="button" className="button"
      onClick={() => openAkraReference({ kind: "review", path: unreviewed.path }, "user", useUiStore.getState().reviewFolder)}>안 본 파일 열기</button>;
  } else if (next?.id === "branch") {
    nextAction = <button type="button" className="button" disabled={busy} onClick={() => focusPublish("branch")}>새 브랜치 이름으로 이동</button>;
  } else if (next?.id === "commit") {
    nextAction = <button type="button" className="button" disabled={busy} onClick={() => focusPublish("commit")}>커밋 메시지로 이동</button>;
  } else if (next?.id === "push" && progress?.pushAvailable) {
    nextAction = <button type="button" className="button" disabled={busy} onClick={() => focusPublish("push")}>push 버튼으로 이동</button>;
  } else if (next?.id === "pr" && progress?.prAvailable) {
    nextAction = <button type="button" className="button" disabled={busy} onClick={() => focusPublish("pr")}>PR 만들기 버튼으로 이동</button>;
  } else if (progress?.receiveFirst) {
    nextAction = <button type="button" className="button" disabled={busy} onClick={() => focusPublish("receive")}>원격 커밋부터 받기</button>;
  } else if (next?.id === "merge" && next.state === "blocked" && progress?.pr && progress.sameHead && result?.ok) {
    const { number, baseBranch } = progress.pr, { branch } = result;
    nextAction = <button type="button" className="button" onClick={() => addToDraft(appendText,
      `${cwd} 의 ${branch} 브랜치가 PR #${number} 의 대상 브랜치 ${baseBranch} 와 충돌합니다. origin 에서 ${baseBranch} 를 새로 가져와 합치고 충돌을 고쳐 주세요. push 는 하지 마세요.`)}>충돌 고치기를 초안에 넣기</button>;
  } else if ((next?.id === "merge" || (next?.state === "blocked" && !canHandOff)) && prUrl) {
    nextAction = <button type="button" className="button" onClick={() => onOpenUrl(prUrl)}>GitHub에서 PR 열기</button>;
  }
  return (
    <section className="review working-tree" data-testid="working-tree" ref={section}>
      {view !== "home" && <ReviewFolders git={git} own={own} shown={cwd} />}
      <header className="review-row review-head" data-testid="review-location" title={`이 PC · ${cwd}`}>
        <span className="review-branch"><Icon name={result?.ok ? "branch" : "folder"} size={13} /><span>{result?.ok ? result.branch ?? "브랜치 없음" : folderName(cwd)}</span></span>
        {result?.ok && <span className="muted" data-testid="working-tree-summary">파일 {result.files.length}개{result.truncated ? " (목록이 길어 일부만)" : ""}</span>}
        {counts && files && files.length > 0 && <span title={`HEAD 기준 · 줄 수를 아는 파일 ${files.filter((file) => file.added !== null && file.removed !== null).length}/${files.length}개의 합계`}><DiffCounts added={counts.added} removed={counts.removed} /></span>}
        {reviewView.source !== "head_worktree" && <button type="button" className="chip-button selected" title="모든 변경으로 돌아가기" data-testid="review-comparison"
          onClick={() => setReviewView({ ...reviewView, source: "head_worktree" })}>
          {COMPARISONS.find(({ id }) => id === reviewView.source)?.label}<Icon name="close" size={11} />
        </button>}
        <span className="bar-spacer" />
        <ViewMenu view={reviewView} onView={setReviewView} loading={reading} onCollapse={() => setCollapses(collapses + 1)} onRefresh={() => tree.refresh()} />
      </header>
      {(progress || verification) && <div className="delivery" data-testid="delivery-progress">
        <div className="delivery-line"><ol className="delivery-steps" aria-label="전달 단계">
          {progress?.steps.map(step => <li key={step.id} className={`delivery-${step.state}`}
            aria-current={step.id === next?.id ? "step" : undefined}>
            {step.state === "done" && <Icon name="check" size={11} />}{step.label}
          </li>)}
          {verification && <li className={verification.missing ? "delivery-active" : "delivery-todo"} data-testid="delivery-verification">검증</li>}
        </ol>
          {/* 단추의 글이 다음 할 일이다. 단추가 없을 때만 따로 쓴다. */}
          {progress && (!verification?.missing || next?.state === "blocked") && (nextAction ?? <span>{next ? `다음: ${next.label}` : "병합까지 끝났습니다."}</span>)}
        </div>
        {verification && <div className="delivery-next">
          <span>{verification.title} · {verification.state === "unavailable" ? "검증 상태 미확인" : verification.missing ? verification.missing.id : "검증 기록 있음"}</span>
          {verification.missing && <button type="button" className="button" onClick={onVerify}>검증 맡기기</button>}
        </div>}
        {canHandOff && <GitHubHandoff key={JSON.stringify([threadId, cwd, navigationRevision, prUrl, headOid, tree.generation, next?.state === "blocked"])}
          github={window.akra.github} threadId={threadId} cwd={cwd} prUrl={prUrl} headOid={headOid}
          navigationRevision={navigationRevision} showChecks={next?.id === "checks" && next.state === "blocked"} />}
      </div>}
      {failure && (
        <div className="error diff-hint" data-testid="working-tree-error">
          작업 트리를 읽을 수 없습니다. {failure} <button type="button" className="button" onClick={() => tree.refresh()}>다시 시도</button>
        </div>
      )}
      {files && files.length === 0 && <div className="muted diff-hint" data-testid="working-tree-empty">바뀐 파일이 없습니다.</div>}
      {panel.phase === "loaded" && files && files.length > 0 && (
        <WorkingTreeFiles key={`files:${cwd}`} files={files} revision={panel.revision} cwd={cwd} git={git} lock={lock} review={tree.review}
          view={reviewView} collapses={collapses} onSource={(source) => setReviewView((view) => ({ ...view, source }))} onChanged={() => tree.refresh(false)} />
      )}
      {progress?.needsBranch && !conflicted && tree.branch.phase === "loaded" && tree.branch.summary.ok && (
        <NewBranch key={`branch:${cwd}`} cwd={cwd} summary={tree.branch.summary} git={git} lock={lock} onDone={(moved) => { tree.refresh(moved); if (moved) focusPublish("commit"); }} />
      )}
      <CommitForm key={cwd} cwd={cwd} status={result?.ok && !reading ? result : null} git={git} busy={busy} onChanged={() => tree.refresh(false)} />
      <BranchCommits cwd={cwd} state={tree.branch} git={git} lock={lock} onChanged={() => tree.refresh()} onOpenUrl={onOpenUrl} />
      {children}
    </section>
  );
}
