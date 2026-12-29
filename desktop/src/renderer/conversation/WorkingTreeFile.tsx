import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { AkraBridge, GitChangedFile, GitFileAction, GitDiffSource, GitDiffSnapshot } from "../../shared/bridge";
import { isConflictStatus, stageState } from "../../shared/gitChange";
import { t } from "../../shared/i18n";
import type { ReviewLineControl } from "../agentUi/desktopAgentReview";
import { Icon, type IconName } from "../design/icons";
import { MenuItem, openOnRightClick, PopMenu } from "../design/PopMenu";
import { toast } from "../session/uiStore";
import type { ActionLock } from "./BranchCommits";
import { ChangedPictures, isPicturePath } from "./ChangedPictures";
import { copyText } from "./copyText";
import { type DiffFile, fileFromDiff } from "./diff";
import { reviewedContent } from "./reviewedContent";
import { DiffBody, DiffCounts, selectablePatch } from "./DiffView";
import { HunkChanges } from "./HunkChanges";
import { SnapshotDiffView } from "./SnapshotDiffView";

export type GitAccess = Pick<AkraBridge, "gitStatus" | "gitRoots" | "gitFileDiff" | "gitChangedText" | "gitPictures" | "gitDiffContext" | "gitFileAction" | "gitOpenFile" | "gitBranchSummary" | "gitCommitDiff" | "gitCommitPictures" | "gitStageAll" | "gitCommit" | "gitPush" | "gitFetch" | "gitFastForward" | "gitNewBranch" | "gitReturnToBase" | "gitCreatePullRequest" | "gitOperator" | "gitHunks" | "gitHunkAction">;

type FileState = { phase: "loading" } | { phase: "loaded"; diff: DiffFile | null; note: string | null; snapshot?: GitDiffSnapshot; content: string | null; /** 이 내용을 읽은 목록의 차례이다. */ revision: number; source?: GitDiffSource } | { phase: "failed"; message: string };

const STATUS_LABEL: Record<string, string> = { M: t("conversation.modified"), A: t("conversation.added"), D: t("conversation.deleted"), R: t("conversation.moved"), C: t("conversation.copiedFile"), U: t("conversation.conflict"), "?": t("conversation.newFile") };

function FilePath({ path }: { path: string }) {
  const name = path.lastIndexOf("/") + 1;
  return <code title={path}><span className="muted">{path.slice(0, name)}</span>{path.slice(name)}</code>;
}

function statusLabel(file: GitChangedFile): string {
  const letter = [...file.status].find((character) => character !== " ") ?? "?";
  return STATUS_LABEL[letter] ?? file.status;
}

const ACTION_LABEL: Record<GitFileAction, string> = { stage: t("conversation.stage"), unstage: t("conversation.unstage"), discard: t("conversation.discard") };
const ACTION_ICON: Record<GitFileAction, IconName> = { stage: "plus", unstage: "minus", discard: "undo" };

/** 파일 하나의 동작이다. `diff` 는 펼친 파일의 diff 를 다루는 항목이다. */
function FileMenu({ cwd, file, git, lock, onChanged, onParts, diff }: {
  cwd: string; file: GitChangedFile; git: GitAccess; lock: ActionLock; onChanged(): void;
  /** HEAD 기준 diff 가 비어 있어도 준다. 스테이지한 뒤 되돌린 파일에는 스테이지 전 변경만 있다. */
  onParts: (() => void) | null;
  diff: { tools: boolean; onTools(): void; snapshot: GitDiffSnapshot | undefined } | null;
}) {
  const { busy, setBusy } = lock;
  const { staged, unstaged } = stageState(file);
  // 충돌 상태의 파일은 여기서 스테이지하거나 버리지 않는다. main 도 거절한다.
  const conflict = isConflictStatus(file.status);
  const run = (action: GitFileAction, path = file.path) => {
    setBusy(true);
    git
      .gitFileAction(cwd, action, path)
      .then(
        (result) => {
          if (result.ok) onChanged();
          else if (!result.cancelled) toast(t("conversation.actionFailed", { action: ACTION_LABEL[action], reason: result.message }));
        },
        (error: unknown) => toast(t("conversation.actionFailed", { action: ACTION_LABEL[action], reason: error instanceof Error ? error.message : String(error) })),
      )
      .finally(() => setBusy(false));
  };
  const openFile = () => {
    git.gitOpenFile(cwd, file.path).catch((error: unknown) => toast(t("conversation.openFileFailed", { reason: error instanceof Error ? error.message : String(error) })));
  };
  return (
    <PopMenu name={t("conversation.fileMenu", { path: file.path })} icon="more" testId="git-file-menu">{(close) => {
      const pick = (act: () => void) => () => { close(); act(); };
      const action = (each: GitFileAction) => <MenuItem icon={ACTION_ICON[each]} disabled={busy} testId={`git-${each}`} onClick={pick(() => run(each))}>{ACTION_LABEL[each]}</MenuItem>;
      return <>
        {!file.directory && <MenuItem icon="pencil" testId="git-open" onClick={pick(openFile)}>{t("conversation.openInEditor")}</MenuItem>}
        <MenuItem icon="file" testId="git-copy-path" onClick={pick(() => copyText(file.path, t("conversation.filePathCopied")))}>{t("conversation.copyFilePath")}</MenuItem>
        {!conflict && unstaged && action("stage")}
        {file.newFolder && !file.directory && <MenuItem icon="folder" disabled={busy} testId="git-stage-folder" onClick={pick(() => run("stage", file.newFolder))}>
          {t("conversation.stageNewFolder")}<span className="menu-hint">{file.newFolder}</span>
        </MenuItem>}
        {!conflict && staged && action("unstage")}
        {onParts && <MenuItem icon="stack" testId="git-parts" onClick={pick(onParts)}>{t("conversation.stageSome")}</MenuItem>}
        {diff && <MenuItem on={diff.tools} icon="search" testId="git-diff-tools" onClick={pick(diff.onTools)}>{t("conversation.findAndRange")}</MenuItem>}
        {!conflict && !file.directory && action("discard")}
        {diff?.snapshot && <p className="muted" data-testid="git-diff-snapshot">
          {SOURCE_LABELS[diff.snapshot.source]} · {diff.snapshot.headOid?.slice(0, 8) ?? t("conversation.beforeFirstCommit")}
        </p>}
      </>;
    }}</PopMenu>
  );
}

/** diff 가 전부가 아니면 그 이유이다. */
function partialNote({ contentStatus, contents }: GitDiffSnapshot): string | null {
  if (contentStatus === "truncated") return t("conversation.partShown");
  if (contentStatus !== "patch_only") return null;
  return contents ? null : t("conversation.partRead");
}

const SOURCE_LABELS: Record<GitDiffSource, string> = {
  worktree_file: t("conversation.sourceFile"),
  head_worktree: t("conversation.headWorktree"),
  head_index: t("conversation.headIndex"),
  index_worktree: t("conversation.indexWorktree"),
  untracked: t("conversation.untracked"),
};

export function ChangedFile({ cwd, file, revision, git, lock, onChanged, open, onOpenChange, source, wrap, localOnly, onLineControl, reviewed, onToggleReviewed }: {
  cwd: string; file: GitChangedFile; /** 목록을 읽은 차례이다. */ revision: number; git: GitAccess; lock: ActionLock; onChanged(): void;
  open: boolean; onOpenChange(open: boolean): void; source: Exclude<GitDiffSource, "untracked">; wrap: boolean;
  localOnly?: boolean; onLineControl?(path: string, control: ReviewLineControl | null): void;
  reviewed?: boolean; onToggleReviewed?(content: string | null, revision: number): void;
}) {
  const [state, setState] = useState<FileState>({ phase: "loading" });
  const comparison = file.untracked ? "untracked" : source;
  const conflict = isConflictStatus(file.status);
  const [stepper, setStepper] = useState<HTMLElement | null>(null);
  /** 사람이 고르기 전에는 null 이다. 줄을 직접 고를 수 없는 표시이면 줄 범위의 칸을 처음부터 보인다. */
  const [toolsPicked, setTools] = useState<boolean | null>(null);
  const [parts, setParts] = useState(false);
  const partsSection = useRef<HTMLElement>(null);
  const details = useRef<HTMLDetailsElement>(null);
  // 메뉴로 연 때에는 그 칸으로 간다. diff 를 읽던 자리에서는 보이지 않을 수 있다.
  useEffect(() => { if (toolsPicked) details.current?.querySelector<HTMLElement>(".snapshot-toolbar input")?.focus(); }, [toolsPicked]);
  useEffect(() => { if (parts) partsSection.current?.scrollIntoView({ block: "nearest" }); }, [parts]);
  useEffect(() => { if (!open) setParts(false); }, [open]);
  const reportLine = useCallback((control: ReviewLineControl | null) => onLineControl?.(file.path, control), [file.path, onLineControl]);
  useEffect(() => {
    if (!open || file.directory) {
      // 다시 열 때 새 줄 참조를 접기 전의 스냅샷에 적용하지 않는다.
      setState(previous => previous.phase === "loading" ? previous : { phase: "loading" });
      return;
    }
    let active = true;
    // 목록을 다시 읽으면 내용도 다시 읽는다. 그동안 앞의 내용을 두고, 같은 내용이면 고른 줄과 찾던 자리를 지킨다.
    setState(previous => previous.phase === "loaded" && previous.source === comparison ? previous : { phase: "loading" });
    git.gitFileDiff(cwd, file.path, file.untracked, conflict ? undefined : comparison, localOnly).then(
      (diff) => {
        if (!active) return;
        const content = reviewedContent(diff), { snapshot } = diff;
        setState(previous => previous.phase === "loaded" && previous.source === comparison && content && previous.content === content
          ? { ...previous, snapshot, revision } : { phase: "loaded", ...fileFromDiff(diff, file.path), snapshot, content, revision, source: comparison });
      },
      (error: unknown) => { if (active) setState({ phase: "failed", message: error instanceof Error ? error.message : String(error) }); },
    );
    return () => { active = false; };
  }, [cwd, file.path, file.untracked, file.directory, revision, open, comparison, conflict, git, localOnly]);

  const current = open && state.phase === "loaded" && state.source === comparison &&
    (comparison === "head_worktree" || comparison === "untracked") ? state : null;
  const shown = open && state.phase === "loaded" && state.source === comparison ? state : null;
  const shownDiff = shown?.diff ?? null;
  const needsRange = useMemo(() => shownDiff !== null && selectablePatch(shownDiff) === null, [shownDiff]);
  const tools = toolsPicked ?? needsRange;
  // 전체 변경(HEAD 기준)을 보는 때만 본 것으로 표시한다. 접은 파일은 누를 때 지금 내용의 번호를 읽는다.
  const canMark = !conflict && !file.directory && (comparison === "head_worktree" || comparison === "untracked");
  const toggleReviewed = () => {
    if (reviewed || current?.content) return onToggleReviewed?.(current?.content ?? null, current?.revision ?? revision);
    git.gitFileDiff(cwd, file.path, file.untracked, comparison, true)
      .then((diff) => onToggleReviewed?.(reviewedContent(diff), revision), () => onToggleReviewed?.(null, revision));
  };
  const status = statusLabel(file);
  const summary = (
    <summary onContextMenu={(event) => {
      const menu = event.currentTarget.querySelector<HTMLButtonElement>("[data-testid=git-file-menu]");
      openOnRightClick(event, () => menu?.click());
    }}>
      <Icon name={open ? "chevronDown" : "chevronRight"} size={13} />
      {file.originalPath && (
        <>
          <code>{file.originalPath}</code>
          {" → "}
        </>
      )}
      <FilePath path={file.path} />
      {/* 보통의 수정은 표시하지 않는다. 표시가 있으면 다른 종류의 변경이다. */}
      {status !== STATUS_LABEL.M && !conflict && <span className={`diff-kind git-status-${file.untracked ? "new" : "changed"}`}>{status}</span>}
      {conflict ? <span className="badge badge-bad">{t("conversation.conflict")}</span> : stageState(file).staged && <span className="badge badge-ok">{t("conversation.staged")}</span>}
      {file.added !== null && file.removed !== null && <DiffCounts added={file.added} removed={file.removed} />}
      <span className="file-actions">
        {open && <span ref={setStepper} />}
        {onToggleReviewed && (reviewed || canMark) && (
          <button type="button" className="chip-button file-reviewed" aria-pressed={reviewed ?? false} data-testid="git-file-reviewed"
            onClick={event => { event.preventDefault(); toggleReviewed(); }}>
            {reviewed && <Icon name="check" size={11} />}{t("conversation.reviewed")}
          </button>
        )}
        <FileMenu cwd={cwd} file={file} git={git} lock={lock} onChanged={onChanged}
          onParts={shown && comparison === "head_worktree" && !conflict && stageState(file).unstaged ? () => setParts(true) : null} diff={shown?.diff ? {
          tools, onTools: () => setTools(!tools), snapshot: shown.snapshot,
        } : null} />
      </span>
    </summary>
  );
  if (file.directory) {
    return (
      <details className="diff-file" data-testid="git-file" open={open} onToggle={(event) => onOpenChange(event.currentTarget.open)}>
        {summary}
        <div className="muted diff-hint">{t("conversation.newFolderHint")}</div>
      </details>
    );
  }
  return (
    <details ref={details} className="diff-file" data-testid="git-file" open={open} onToggle={(event) => onOpenChange(event.currentTarget.open)}>
      {summary}
      {open && state.phase === "loading" && <div className="muted diff-hint">{t("common.loading")}</div>}
      {open && state.phase === "failed" && <div className="error diff-hint">{state.message}</div>}
      {open && state.phase === "loaded" && !shown && <div className="muted diff-hint">{t("common.loading")}</div>}
      {shown && <>
        {shown.snapshot && partialNote(shown.snapshot) && <div className="muted diff-hint" data-testid="git-diff-partial">{partialNote(shown.snapshot)}</div>}
        {conflict && <div className="muted diff-hint">{t("conversation.conflictFile")}</div>}
        {shown.diff && (shown.snapshot
          ? <SnapshotDiffView key={shown.content} cwd={cwd} file={shown.diff} snapshot={shown.snapshot} git={git} onLineControl={reportLine}
              tools={{ stepper, shown: tools, wrap }} />
          : <DiffBody key={file.path} file={shown.diff} />)}
        {shown.snapshot?.contentStatus === "binary" && isPicturePath(file.path)
          ? <ChangedPictures key={shown.snapshot.snapshotId} path={file.path} read={() => git.gitPictures(cwd, shown.snapshot!.snapshotId)}>
              <div className="muted diff-hint">{shown.note}</div>
            </ChangedPictures>
          : shown.note && <div className="muted diff-hint">{shown.note}</div>}
        {parts && <section ref={partsSection} aria-label={t("conversation.stageSome")}>
          <HunkChanges cwd={cwd} path={file.path} revision={revision} git={git} lock={lock} onChanged={onChanged} />
        </section>}
      </>}
    </details>
  );
}
