import { useVirtualizer } from "@tanstack/react-virtual";
import { type KeyboardEvent, type ReactNode, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal, flushSync } from "react-dom";
import { t } from "../../shared/i18n";
import { useCompositionCommit } from "../conversation/useCompositionCommit";
import { realFolder, useRealFolders } from "../session/realFolders";
import { type BadgeFolder, findRows, GIT_GRAPH_PAGE_LIMIT_MAX, type LoadedGitGraph, nextMatch, refLabels, scrollTopAfterRowsChange, threadBadges } from "./gitGraph";
import { neighborRow } from "./branchDistance";
import { type GitOperationPlan, operationTitle } from "./gitOperations";
import { graphWidth, ROW_HEIGHT } from "./graphGeometry";
import { DRAG_BRANCH,GROUP_DROP } from "./GroupPlanControls";
import { GraphRow } from "./GraphRow";
import { openCommitActions } from "./openCommitActions";
import type { GitGraph } from "./useGitGraph";

/** 읽은 줄의 끝에서 이만큼 앞에 오면 다음 쪽을 읽는다. */
const LOAD_AHEAD_ROWS = 60;
/** "다음 찾기" 한 번이 더 읽는 쪽의 최댓값이다. 한 쪽은 `GIT_GRAPH_PAGE_LIMIT_MAX` 줄이다. */
const FIND_MORE_PAGES = 10;
function rowElementId(commit: string): string {
  return `git-row-${commit}`;
}

interface GraphRowsProps {
  graph: GitGraph & { state: LoadedGitGraph };
  folders: readonly BadgeFolder[];
  selected: string | null;
  /** 실행 전의 계획이다. 결과의 자리를 점선으로 그린다. */
  preview: GitOperationPlan | null;
  /** 줄 목록의 맨 위에 둔다 ("커밋하지 않은 변경"). */
  top: ReactNode;
  /** 찾기 칸을 둘 자리이다. 필터 단추와 한 줄에 있다. */
  findSlot: HTMLElement | null;
  /** 이 줄들만 또렷하게 보이고, 화살표는 이 안에서 움직인다. */
  scope: ReadonlySet<string> | null;
  /** 고른 범위의 이름이다. 이것이 바뀔 때에만 그 첫 줄로 간다. `scope` 는 목록을 더 읽을 때마다 새로 만든다. */
  scopeName: string;
  unpushed: ReadonlySet<string>;
  openThreadId: string | null;
  /** 여러 개 고르는 중이면 고른 커밋이다. 아니면 `null` 이다. */
  picks: readonly string[] | null;
  togglePick(commit: string): void;
  onSelect(commit: string): void;
  onOpenThread(threadId: string): void;
}

export function GraphRows({ graph, folders, selected, preview, top, findSlot, scope, scopeName, unpushed, openThreadId, picks, togglePick, onSelect, onOpenThread }: GraphRowsProps) {
  const { state, loadMore } = graph;
  const scrollRef = useRef<HTMLDivElement>(null);
  const [query, setQuery] = useState("");
  const [searching, setSearching] = useState(false);
  const labels = useMemo(() => refLabels(state.refs, state.head), [state.refs, state.head]);
  const known = useRealFolders();
  const badges = useMemo(() => threadBadges(
    state.worktrees.map((worktree) => ({ ...worktree, path: realFolder(known, worktree.path) })), folders.map((folder) => ({ ...folder, cwd: realFolder(known, folder.cwd) }))), [state.worktrees, folders, known]);
  const width = useMemo(() => graphWidth(state.rows), [state.rows]);
  const matches = useMemo(() => findRows(state.rows, labels, query), [state.rows, labels, query]);
  const matched = useMemo(() => new Set(matches), [matches]);
  const planned = useMemo(() => (preview?.after ? { commit: preview.after.commit, name: preview.branch ?? "HEAD", title: operationTitle(preview.operation, preview.branch) } : null), [preview]);
  // 찾기와 화살표는 줄만 옮긴다. 좁은 패널에서는 연 커밋이 목록을 덮기 때문이다. 옆에 커밋이 열려 있으면 그 커밋을 바꾼다.
  const [cursor, setCursor] = useState(selected);
  if (selected !== null && cursor !== selected) setCursor(selected);
  const active = selected ?? cursor;
  const go = selected === null ? setCursor : onSelect;
  const selectedIndex = useMemo(() => (active === null ? -1 : state.rows.findIndex((row) => row.id === active)), [state.rows, active]);
  // 상대 시간의 기준이다. 목록을 다시 읽을 때만 바꾼다. 줄을 그릴 때마다 시계를 읽지 않는다.
  const now = useMemo(() => Date.now(), [state.refs]);
  const virtualizer = useVirtualizer({
    count: state.rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    getItemKey: (index) => state.rows[index]?.id ?? index,
    overscan: 12,
  });
  const items = virtualizer.getVirtualItems();
  const lastVisible = items[items.length - 1]?.index ?? 0;
  const wantsMore = state.next !== null && !state.loadingMore && state.moreError === null && lastVisible >= state.rows.length - LOAD_AHEAD_ROWS;
  useEffect(() => {
    if (wantsMore) void loadMore();
  }, [wantsMore, loadMore]);

  // 저장소가 바뀌어서 줄이 바뀌면, 화면 맨 위에 있던 커밋이 같은 자리에 남게 스크롤을 옮긴다. 뒤에 줄을 이은 때는
  // 위치가 같으므로 아무 일도 없다.
  const previousRows = useRef(state.rows);
  useLayoutEffect(() => {
    const element = scrollRef.current;
    if (element && previousRows.current !== state.rows) {
      const top = scrollTopAfterRowsChange(previousRows.current, state.rows, element.scrollTop);
      if (top !== element.scrollTop) element.scrollTop = top;
    }
    previousRows.current = state.rows;
  }, [state.rows]);

  const select = (index: number) => {
    const row = state.rows[index];
    if (!row) return;
    go(row.id);
    virtualizer.scrollToIndex(index, { align: "auto" });
  };

  // 다음 찾은 줄로 간다. 읽은 줄에 더 없으면 다음 쪽들을 읽으며 찾는다. 끝까지 없으면 처음의 찾은 줄로 돌아간다.
  const findNext = async (step: 1 | -1) => {
    if (query.trim() === "") return;
    // 지금 줄이 찾은 줄이 아니면, 아래에 없어도 위에 읽은 것이 있으면 그리로 간다. 더 읽기는 마지막 찾은 줄에서 한다.
    const ahead = step === 1 ? matches.find((index) => index > selectedIndex) ?? (matches.includes(selectedIndex) ? undefined : matches[0]) : undefined;
    if (step === -1 || ahead !== undefined || state.next === null) {
      const target = ahead ?? nextMatch(matches, selectedIndex, step);
      if (target !== null) select(target);
      return;
    }
    setSearching(true);
    let loaded: LoadedGitGraph = state;
    for (let page = 0; page < FIND_MORE_PAGES && loaded.next !== null; page += 1) {
      const more = await loadMore(GIT_GRAPH_PAGE_LIMIT_MAX);
      if (!more) break;
      const found = findRows(more.rows.slice(loaded.rows.length), refLabels(more.refs, more.head), query)[0];
      if (found !== undefined) {
        go(more.rows[loaded.rows.length + found]!.id);
        setSearching(false);
        return;
      }
      loaded = more;
    }
    setSearching(false);
    const first = loaded.next === null ? matches[0] : undefined;
    if (first !== undefined) select(first);
  };

  // 찾기로 고른 줄이 방금 읽은 쪽에 있으면, 줄이 그려진 뒤에 그 자리로 간다.
  useEffect(() => {
    if (selectedIndex >= 0) virtualizer.scrollToIndex(selectedIndex, { align: "auto" });
    // 선택이 바뀔 때만 옮긴다. 줄을 더 읽을 때마다 고른 줄로 돌아가지 않는다.
  }, [active]);

  // 범위를 고르면 그 첫 줄이 보이게 한다.
  useEffect(() => {
    const first = scope ? state.rows.findIndex((row) => scope.has(row.id)) : -1;
    if (first >= 0) virtualizer.scrollToIndex(first, { align: "auto" });
  }, [scopeName]);

  const onListKey = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.target !== event.currentTarget) return;
    if (event.key === "Enter" && active !== null) {
      event.preventDefault();
      if (picks === null) onSelect(active);
      else togglePick(active);
    }
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    event.preventDefault();
    const step = event.key === "ArrowDown" ? 1 : -1;
    // 고른 줄이 없으면 화면의 첫 줄부터 본다.
    const first = Math.max(0, Math.ceil((scrollRef.current?.scrollTop ?? 0) / ROW_HEIGHT));
    const next = active === null && !scope ? state.rows[first]?.id : neighborRow(state.rows, scope, active, step);
    if (next) go(next);
  };

  const position = matches.indexOf(selectedIndex);
  const ime = useCompositionCommit();
  return (
    <>
      {findSlot && createPortal(<div className="git-find" role="search">
        <input
          type="search"
          value={query}
          placeholder={t("git.findPlaceholder")}
          aria-label={t("git.findCommits")}
          data-testid="git-graph-find"
          onChange={(event) => setQuery(event.target.value)}
          {...ime.props}
          onKeyDown={(event) => {
            if (ime.isCommitKey(event)) return;
            if (event.key === "Enter") void findNext(event.shiftKey ? -1 : 1);
            if (event.key === "Escape") setQuery("");
          }}
        />
        {query.trim() !== "" && (
          <>
            <span className="muted" aria-live="polite" data-testid="git-graph-find-count">
              {searching ? t("git.finding") : matches.length === 0 ? t("git.none") : position >= 0 ? t("git.matchPosition", { position: position + 1, count: matches.length }) : t("git.matchCount", { count: matches.length })}
              {!searching && state.next !== null && ` ${t("git.ofRead", { count: state.rows.length })}`}
            </span>
            <button type="button" disabled={searching || matches.length === 0} onClick={() => void findNext(-1)} data-testid="git-graph-find-previous">
              {t("git.previous")}
            </button>
            <button type="button" disabled={searching || (matches.length === 0 && state.next === null)} onClick={() => void findNext(1)} data-testid="git-graph-find-next">
              {t("git.next")}
            </button>
          </>
        )}
      </div>, findSlot)}
      {top}
      <div
        className="work-scroll git-graph-scroll"
        ref={scrollRef}
        tabIndex={0}
        role="listbox"
        aria-label={t("git.commits")}
        aria-activedescendant={active !== null && selectedIndex >= 0 ? rowElementId(active) : undefined}
        onKeyDown={onListKey}
        data-testid="git-graph-scroll"
      >
        <div className="git-graph-rows" style={{ height: virtualizer.getTotalSize() }} role="presentation">
          {items.map((item) => {
            const row = state.rows[item.index]!;
            const dimmed = row.outsideFilter || row.backupOnly || (scope !== null && !scope.has(row.id)) || (matches.length > 0 && !matched.has(item.index));
            return (
              <div
                key={item.key}
                id={rowElementId(row.id)}
                className={`git-row${row.id === active ? " git-row-selected" : ""}${dimmed ? " git-row-dim" : ""}`}
                style={{ transform: `translateY(${item.start}px)` }}
                role="option"
                aria-selected={row.id === active}
                onDragOver={event=>{if(event.dataTransfer.types.includes(DRAG_BRANCH))event.preventDefault();}}
                onDrop={event=>{const current=state.refs.find(r=>r.kind==="local_branch"&&r.head);if(!current||row.id===state.head||event.dataTransfer.getData(DRAG_BRANCH)!==current.name)return;event.preventDefault();flushSync(()=>onSelect(row.id));window.dispatchEvent(new Event(GROUP_DROP));}}
                onClick={() => picks === null ? onSelect(row.id) : togglePick(row.id)}
                onContextMenu={(event) => {
                  event.preventDefault();
                  flushSync(() => onSelect(row.id));
                  // 누른 단추를 떼면 브라우저가 새로 뜬 메뉴를 닫는다. macOS 는 떼기 전에, Windows 는 뗀 뒤에 이 사건을 준다.
                  const open = () => setTimeout(openCommitActions);
                  if (event.buttons === 0) open();
                  else window.addEventListener("pointerup", open, { once: true });
                }}
                data-testid="git-graph-row"
                data-commit={row.id}
              >
                <span className="git-row-gutter">
                  {picks !== null ? <input type="checkbox" aria-label={t("git.pickRow", { title: row.subject })} checked={picks.includes(row.id)} onClick={(event) => event.stopPropagation()} onChange={() => togglePick(row.id)} />
                    : unpushed.has(row.id) && <span className="git-row-unpushed" role="img" title={t("git.notPushedHint")} aria-label={t("git.notPushed")}>↑</span>}
                </span>
                <GraphRow row={row} width={width} labels={labels.get(row.id)} badges={badges.get(row.id)} head={row.id === state.head} planned={planned?.commit === row.id ? planned : undefined} now={now} openThreadId={openThreadId} onOpenThread={onOpenThread} />
              </div>
            );
          })}
        </div>
        {state.loadingMore && <p className="muted work-section">{t("git.readingMore")}</p>}
        {state.moreError !== null && (
          <div className="error work-section" data-testid="git-graph-more-error">
            {state.moreError}{" "}
            <button type="button" onClick={() => void loadMore()}>
              {t("common.retry")}
            </button>
          </div>
        )}
      </div>
    </>
  );
}
