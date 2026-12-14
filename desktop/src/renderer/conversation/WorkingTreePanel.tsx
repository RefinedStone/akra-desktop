// 열린 스레드 cwd 의 작업 트리 변경이다 (R1). main 이 git 으로 바뀐 파일 목록을 읽고, 파일 diff 는 펼칠 때 하나씩
// 읽는다. 목록은 스레드를 열 때와 턴이 끝날 때 읽는다. 위 막대의 변경 줄 수와 오른쪽 `변경` 패널이 함께 쓴다 (R10).
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";

import type { GitChangedFile, GitDiffSource, GitStatusResult } from "../../shared/bridge";
import { MAX_DESKTOP_AGENT_REVIEW_ITEMS, type DesktopAgentReviewItem } from "../../shared/desktopAgent";
import { isConflictStatus, stageState } from "../../shared/gitChange";
import { registerReviewNavigation, type ReviewLineControl } from "../agentUi/desktopAgentReview";
import { folderName } from "../sidebar/threadStatus";
import { Icon } from "../design/icons";
import { openAkraReference, usePendingReference } from "../session/akraReferences";
import { isRemoteExecution } from "../session/akraExecution";
import { useDesktopStore } from "../session/desktopStore";
import { toast, toggleTerminal, useUiStore } from "../session/uiStore";
import { type ActionLock, BranchCommits, type BranchState } from "./BranchCommits";
import { type DiffFile, diffFileFromChange, parseGitDiff } from "./diff";
import { DiffCounts, DiffStyleToggle } from "./DiffView";
import { GitHubHandoff } from "./GitHubHandoff";
import { deliveryProgress } from "./deliveryProgress";
import type { ThreadVerification } from "./threadVerification";
import { useReviewedFiles } from "./useReviewedFiles";
import { ChangedFile, SOURCE_LABELS, type GitAccess } from "./WorkingTreeFile";
import { filterChangedFiles } from "./workingTreeNavigation";

type PanelState = { phase: "idle" } | { phase: "loading" } | { phase: "loaded"; cwd: string; result: GitStatusResult } | { phase: "failed"; message: string };

export interface WorkingTree {
  cwd: string | null;
  panel: PanelState;
  /** 브랜치의 커밋과 PR 이다. 작업 트리 목록과 같은 때에 읽는다. */
  branch: BranchState;
  review: ReturnType<typeof useReviewedFiles>;
  /** 다시 읽을 때마다 늘어난다. 파일 diff 도 새로 읽도록 목록 key 로 쓴다. */
  generation: number;
  /** 다시 읽는다. `fresh` 가 false 이면 잠깐 저장해 둔 PR 을 쓴다 (파일 동작 뒤). 기본은 PR 도 다시 묻는다. */
  refresh(fresh?: boolean): void;
}

/** 열린 스레드 폴더의 작업 트리를 읽는다. 폴더가 바뀔 때와 턴이 끝날 때 다시 읽는다. */
export function useWorkingTree(git: GitAccess, localOnly = false): WorkingTree {
  // The local store keeps its last transcript while another view owns the screen.
  const inThread = useUiStore(state => state.view === "thread");
  const cwd = useDesktopStore(state => inThread && state.transcript?.threadId === state.openThreadId
    && !isRemoteExecution(state.transcript?.execution) ? state.transcript?.cwd ?? null : null);
  const reviewScope = useDesktopStore((state) => JSON.stringify([
    state.connection?.endpoint, state.transcript?.threadId, state.transcript?.cwd,
  ]));
  const lastTurnStatus = useDesktopStore((state) => state.transcript?.turns.at(-1)?.status ?? null);
  const [panel, setPanel] = useState<PanelState>({ phase: "idle" });
  const [branch, setBranch] = useState<BranchState>({ phase: "idle" });
  /** 늦게 끝난 이전 요청이 새 결과를 덮지 않게 한다. */
  const requestCounter = useRef(0);
  const activeFolder = useRef(cwd);
  const generation = requestCounter.current;
  const reviewStatus = useMemo(() => panel.phase === "loaded" && panel.cwd === cwd && panel.result.ok
    ? { cwd: panel.cwd, files: panel.result.files, truncated: panel.result.truncated, generation } : null, [panel, cwd, generation]);
  const review = useReviewedFiles(reviewScope, reviewStatus, git);

  const refresh = (target: string, fresh: boolean) => {
    // A file action may finish after its panel has been replaced.
    if (target !== activeFolder.current) return;
    const request = ++requestCounter.current;
    setPanel({ phase: "loading" });
    git.gitStatus(target, localOnly).then(
      (result) => {
        if (request === requestCounter.current) setPanel({ phase: "loaded", cwd: target, result });
      },
      (error: unknown) => {
        if (request === requestCounter.current) {
          setPanel({ phase: "failed", message: error instanceof Error ? error.message : String(error) });
        }
      },
    );
    // PR 을 읽는 gh 는 느릴 수 있다. 그동안 이전 커밋 목록을 그대로 보여 준다.
    setBranch((previous) => (previous.phase === "loaded" ? previous : { phase: "loading" }));
    git.gitBranchSummary(target, fresh, localOnly).then(
      (summary) => {
        if (request === requestCounter.current) setBranch({ phase: "loaded", summary });
      },
      (error: unknown) => {
        if (request === requestCounter.current) {
          setBranch({ phase: "failed", message: error instanceof Error ? error.message : String(error) });
        }
      },
    );
  };

  // 다른 폴더의 스레드로 바뀌면 이전 결과를 버리고 새 폴더를 읽는다.
  useLayoutEffect(() => {
    activeFolder.current = cwd;
    requestCounter.current += 1;
    setPanel({ phase: "idle" });
    setBranch({ phase: "idle" });
    if (cwd) {
      refresh(cwd, false);
    }
  }, [cwd, localOnly]); // 폴더나 검토의 원격 조회 범위가 바뀌면 읽는다.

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

  return { cwd, panel: panel.phase === "loaded" && panel.cwd !== cwd ? { phase: "idle" } : panel,
    branch, review, generation, refresh: (fresh = true) => cwd && refresh(cwd, fresh) };
}

/** 줄 수를 아는 파일의 더한 줄과 지운 줄의 합이다. 아직 읽지 못했으면 null 이다. */
export function workingTreeCounts(tree: WorkingTree): { branch: string | null; added: number; removed: number } | null {
  if (tree.panel.phase !== "loaded" || !tree.panel.result.ok) return null;
  const { branch, files } = tree.panel.result;
  return { branch, added: files.reduce((sum, file) => sum + (file.added ?? 0), 0), removed: files.reduce((sum, file) => sum + (file.removed ?? 0), 0) };
}

function WorkingTreeFiles({ files, cwd, git, lock, review, onChanged }: {
  files: GitChangedFile[]; cwd: string; git: GitAccess; lock: ActionLock; review: WorkingTree["review"]; onChanged(): void;
}) {
  const [source, setSource] = useState<Exclude<GitDiffSource, "untracked" | "worktree_file">>("head_worktree");
  const [query, setQuery] = useState("");
  const [opened, setOpened] = useState<Set<string>>(new Set());
  const [localReads, setLocalReads] = useState<Set<string>>(new Set());
  const [selected, setSelected] = useState<string | null>(null);
  const list = useRef<HTMLDivElement>(null);
  const controls = useRef(new Map<string, ReviewLineControl>());
  const pendingLine = useRef<{ path: string; line: number } | null>(null);
  const revealLine = useCallback((path: string, control: ReviewLineControl) => {
    const pending = pendingLine.current;
    if (pending?.path !== path) return;
    pendingLine.current = null;
    if (!control.go("new", pending.line)) toast("변경 후 원문에서 해당 줄을 확인할 수 없습니다.");
  }, []);
  const issued = useRef(new Map<string, { path: string; version: symbol; snapshotId: string | undefined }>());
  const version = useMemo(() => Symbol(), [cwd, files, query, source]);
  const visible = filterChangedFiles(files, query);
  const navigable = visible.filter((file) => !file.directory);
  const setLineControl = useCallback((path: string, control: ReviewLineControl | null) => {
    if (control) {
      controls.current.set(path, control);
      revealLine(path, control);
    } else controls.current.delete(path);
  }, [revealLine]);
  useLayoutEffect(() => {
    const pending = pendingLine.current;
    if (pending && (source !== "head_worktree" || !opened.has(pending.path) || selected !== pending.path)) {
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
  usePendingReference("review", true, ({ path, line }) => {
    pendingLine.current = null;
    if (!files.some((file) => file.path === path && !file.directory)) { toast(`변경 목록에 없는 파일입니다: ${path}`); return; }
    pendingLine.current = line ? { path, line } : null;
    setQuery("");
    setSource("head_worktree");
    setSelected(path);
    setOpened((previous) => new Set(previous).add(path));
    const control = source === "head_worktree" ? controls.current.get(path) : undefined;
    if (control) revealLine(path, control);
    if (!line || !control) requestAnimationFrame(() => findRow(path)?.scrollIntoView({ block: "start" }));
  });
  const counts = files.filter((file) => file.added !== null && file.removed !== null);
  return <>
    <div className="review-toolbar working-tree-navigation" style={{ flexWrap: "wrap" }}>
      <label className="review-comparison"><span>비교 </span><select aria-label="비교" value={source} onChange={(event) => {
        const value = event.target.value;
        if (value === "head_worktree" || value === "head_index" || value === "index_worktree") setSource(value);
      }}>
        <option value="head_worktree">{SOURCE_LABELS.head_worktree}</option>
        <option value="head_index">{SOURCE_LABELS.head_index}</option>
        <option value="index_worktree">{SOURCE_LABELS.index_worktree}</option>
      </select></label>
      <span className="muted review-totals">HEAD 기준 확인된 합계 <DiffCounts added={counts.reduce((sum, file) => sum + (file.added ?? 0), 0)} removed={counts.reduce((sum, file) => sum + (file.removed ?? 0), 0)} /> · {counts.length}/{files.length}개</span>
      <input aria-label="변경 파일 경로 찾기" placeholder="파일 경로 찾기" value={query} onChange={(event) => { setQuery(event.target.value); setSelected(null); }}
        onKeyDown={(event) => { if (event.key !== "Enter" || event.nativeEvent.isComposing) return;
          event.preventDefault(); move(event.shiftKey ? -1 : 1); }} />
      <button type="button" className="button" onClick={() => move(-1)} disabled={navigable.length === 0}>이전 파일</button>
      <button type="button" className="button" onClick={() => move(1)} disabled={navigable.length === 0}>다음 파일</button>
      <button type="button" className="button" onClick={() => setOpened(new Set())}>전체 접기</button>
      <span className="muted" title="경로만 검색 · Enter 다음 파일">{visible.length}/{files.length}개</span>
    </div>
    <div className="working-tree-files diff-file-list" ref={list}>
      {visible.map((file) => <div key={file.status + ":" + file.path} data-git-path={file.path}>
        <ChangedFile cwd={cwd} file={file} git={git} lock={lock} onChanged={onChanged} localOnly={localReads.has(file.path)} onLineControl={setLineControl}
          open={opened.has(file.path)} source={source} reviewed={review.reviewed.has(file.path)}
          onToggleReviewed={snapshotId => review.toggle(file.path, snapshotId)}
          onOpenChange={(open) => { if (open) setSelected(file.path); setOpened((previous) => {
            if (previous.has(file.path) === open) return previous;
            const next = new Set(previous); if (open) next.add(file.path); else next.delete(file.path); return next;
          }); }} />
      </div>)}
    </div>
  </>;
}

export function WorkingTreePanel({ tree, git, onOpenUrl, children, verification, onVerify }: {
  tree: WorkingTree; git: GitAccess; onOpenUrl(url: string): void; children?: React.ReactNode;
  verification?: ThreadVerification;
  onVerify?(): void;
}) {
  const { cwd, panel } = tree;
  const [busy, setBusy] = useState(false);
  const section = useRef<HTMLElement>(null);
  const terminalOpen = useUiStore(state => state.terminalOpen);
  const view = useUiStore(state => state.view);
  const navigationRevision = useUiStore(state => state.navigationRevision);
  const threadId = useDesktopStore(state => state.transcript?.threadId === state.openThreadId &&
    !isRemoteExecution(state.transcript?.execution) && state.transcript?.cwd === cwd ? state.openThreadId : null);
  if (!cwd) {
    return <p className="muted empty" role="status" data-testid="review-no-workspace">
      {view === "remote" ? "이 대화의 변경 파일을 조회할 수 없습니다. 이 PC의 변경을 보려면 프로젝트에서 대화를 여세요."
        : "프로젝트에서 대화를 열면 이 PC의 해당 작업 폴더 변경을 볼 수 있습니다."}
    </p>;
  }
  const result = panel.phase === "loaded" ? panel.result : null;
  const failure = panel.phase === "failed" ? panel.message : result && !result.ok ? result.message : null;
  const files = result?.ok ? result.files : null;
  const progress = deliveryProgress(tree);
  const next = progress?.next;
  const unreviewed = files?.find(file => !file.directory && !tree.review.reviewed.has(file.path));
  const focusPublish = (kind: "push" | "pr") => section.current?.querySelector<HTMLElement>(`[data-delivery-action="${kind}"]`)?.focus();
  const prUrl = progress?.pr?.url;
  const headOid = progress?.pr?.headOid;
  const canHandOff = view === "thread" && threadId && prUrl && headOid && progress?.pr?.state === "OPEN";
  let nextAction = null;
  if (next?.id === "review" && unreviewed) {
    nextAction = <button type="button" className="button"
      onClick={() => openAkraReference({ kind: "review", path: unreviewed.path })}>안 본 파일 열기</button>;
  } else if (next?.id === "commit" && !terminalOpen) {
    nextAction = <button type="button" className="button" onClick={toggleTerminal}>커밋할 터미널 열기</button>;
  } else if (next?.id === "push" && progress?.pushAvailable) {
    nextAction = <button type="button" className="button" disabled={busy} onClick={() => focusPublish("push")}>푸시 버튼으로 이동</button>;
  } else if (next?.id === "pr" && progress?.prAvailable) {
    nextAction = <button type="button" className="button" disabled={busy} onClick={() => focusPublish("pr")}>PR 만들기 버튼으로 이동</button>;
  } else if ((next?.id === "merge" || (next?.state === "blocked" && !canHandOff)) && prUrl) {
    nextAction = <button type="button" className="button" onClick={() => onOpenUrl(prUrl)}>GitHub에서 PR 열기</button>;
  }
  return (
    <section className="review working-tree" data-testid="working-tree" ref={section}>
      <div className="review-location" data-testid="review-location" title={cwd}>
        <Icon name="folder" size={14} />
        <strong>이 PC · {folderName(cwd)}</strong>
        {result?.ok && <span><Icon name="branch" size={12} /> {result.branch ?? "브랜치 없음"}</span>}
      </div>
      {(progress || verification) && <div className="delivery" data-testid="delivery-progress">
        <ol className="delivery-steps" aria-label="전달 단계">
          {progress?.steps.map(step => <li key={step.id} className={`delivery-${step.state}`}
            aria-current={step.id === next?.id ? "step" : undefined}>
            {step.state === "done" && <Icon name="check" size={11} />}{step.label}
          </li>)}
          {verification && <li className={verification.missing ? "delivery-active" : "delivery-todo"} data-testid="delivery-verification">검증</li>}
        </ol>
        {progress && (!verification?.missing || next?.state === "blocked") && <div className="delivery-next">
          <span>{next ? `다음: ${next.label}` : "병합까지 끝났습니다."}</span>{nextAction}
        </div>}
        {verification && <div className="delivery-next">
          <span>{verification.title} · {verification.state === "unavailable" ? "검증 상태 미확인" : verification.missing ? verification.missing.id : "검증 기록 있음"}</span>
          {verification.missing && <button type="button" className="button" onClick={onVerify}>검증 맡기기</button>}
        </div>}
        {canHandOff && <GitHubHandoff key={JSON.stringify([threadId, cwd, navigationRevision, prUrl, headOid, tree.generation, next?.state === "blocked"])}
          github={window.akra.github} threadId={threadId} cwd={cwd} prUrl={prUrl} headOid={headOid}
          navigationRevision={navigationRevision} showChecks={next?.state === "blocked"} />}
      </div>}
      <div className="review-toolbar">
        {result?.ok && (
          <span className="muted" data-testid="working-tree-summary">
            파일 {result.files.length}개{result.truncated ? " (목록이 길어 일부만)" : ""}
          </span>
        )}
        <span className="bar-spacer" />
        <DiffStyleToggle />
        <button type="button" className="button" onClick={() => tree.refresh()} disabled={panel.phase === "loading"}>
          {panel.phase === "loading" ? "읽는 중…" : "새로 고침"}
        </button>
      </div>
      {failure && (
        <div className="error diff-hint" data-testid="working-tree-error">
          작업 트리를 읽을 수 없습니다. {failure}
        </div>
      )}
      {files && files.length === 0 && <div className="muted diff-hint" data-testid="working-tree-empty">바뀐 파일이 없습니다.</div>}
      {files && files.length > 0 && (
        <WorkingTreeFiles key={tree.generation} files={files} cwd={cwd} git={git} lock={{ busy, setBusy }} review={tree.review} onChanged={() => tree.refresh(false)} />
      )}
      <BranchCommits cwd={cwd} state={tree.branch} git={git} lock={{ busy, setBusy }} onChanged={() => tree.refresh()} onOpenUrl={onOpenUrl} />
      {children}
    </section>
  );
}
