// 사이드바: 작업 폴더(스레드 cwd)별 스레드 목록이다 (D-16). 스레드마다 상태를 표시한다: 진행 중, 승인 대기, 실패, 읽지 않음.
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";

import { AkraEntry, useAkraOpened } from "../akra/AkraEntry";

import type { ConnectionState, FreeSpace } from "../../shared/bridge";
import { t } from "../../shared/i18n";
import { remoteComposerKey } from "../conversation/composerAction";
import { copyText } from "../conversation/copyText";
import { targetKey } from "../conversation/fileAttachment";
import { useImageDrafts } from "../conversation/imageAttachments";
import { Icon } from "../design/icons";
import { useReturnFocus } from "../design/useReturnFocus";
import { codexVersionNote } from "../session/codexVersion";
import { CLAUDE_HOST } from "../session/desktopSession";
import { executionGroups, executionText, toolHostText, type ToolHostList } from "../session/akraExecution";
import { remoteHostKey, remoteHostStore, useDesktopStore, type WorkspaceThread } from "../session/desktopStore";
import { accountServiceHost, closeChat, closeDot, isDotDockVisible, MOD_KEY, openSettings, showChat, showDot, showHome, shownRemoteHosts, showView, toast, toggleTheme, useUiStore } from "../session/uiStore";
import { useShownFolder } from "../session/localConversation";
import { openNewThread } from "../session/newThread";
import { limitWindows, resetLabel, useAccountLimits, windowLabel } from "../session/accountLimits";
import { LimitResetButton } from "../views/LimitResetButton";
import { DotAvatar } from "../views/DotChat";
import { useZoomFactor, zoomStyle } from "../views/useZoom";
import { ArchivedThreads } from "./ArchivedThreads";
import { ClaudeOffer } from "./ClaudeOffer";
import { CHOOSE_KEYS, useThreadChoice } from "./threadChoice";
import { type ThreadActions, ThreadMenu, ThreadRenameInput } from "./ThreadMenu";
import { ATTENTION_GROUPS, attentionThreads, type AttentionThread } from "./threadAttention";
import { claudePlace, useClaudeRows, useFolderParents } from "./resumeThreads";
import { useThreadMarks } from "./threadMarks";
import { useThreadPins } from "./threadPins";
import { useFleetItems, useFleetRows } from "../kernel/fleetFeed";
import { archiveBlocked, branchLabel, folderName, inOrder, placeName, type ProjectSection, projectSections, relativeAge, threadMark, type ThreadMark, usualBranch } from "./threadStatus";

export type { ThreadActions } from "./ThreadMenu";

function openThreadFolder(folder: string): void {
  void window.akra.openFolder(folder).then((opened) => { if (!opened) toast(t("common.folderOpenFailed")); });
}

function failure(cause: unknown): string {
  return cause instanceof Error ? cause.message : String(cause);
}

const PHASE_LABEL: Record<ConnectionState["phase"], string> = {
  connecting: t("common.connecting"),
  connected: t("common.connected"),
  disconnected: t("common.disconnected"),
};

const MARK_LABEL: Record<ThreadMark, string> = {
  running: t("common.running"),
  approval: t("sidebar.awaitingApproval"),
  question: t("sidebar.agentAsked"),
  unread: t("sidebar.unread"),
  failed: t("common.failed"),
  idle: "",
};

export function StatusMark({ mark }: { mark: ThreadMark }) {
  return <span className={`status-mark status-mark-${mark}`} role="img" aria-label={MARK_LABEL[mark]} title={MARK_LABEL[mark]} />;
}

/** 현황판의 "할 일 N개" 와 같은 수이다. */
function FleetBadge() {
  const count = useFleetRows().rows.filter((row) => !row.snoozed).length;
  return count > 0 ? <span className="badge badge-warn" data-testid="fleet-badge">{count}</span> : null;
}

/** 폴더 안의 줄에 이유나 다른 브랜치가 있어서 둘째 줄이 필요한지이다. */
function needsSecondLine({ thread, group }: AttentionThread, usual: string | null | undefined): boolean {
  return group === "mine" || group === "read" || (thread.branch !== null && thread.branch !== usual);
}

/**
 * 보내지 않은 글이나 의견, 그림이 이 대화의 입력창에 남아 있으면 연필을 보인다. Codex 의 그림과, 아직 옮기지 않은 예전 초안은
 * `legacyKey` 에 있다. 입력창이 열 때 옮긴다 (`migrateThreadDraft`).
 */
function UnsentMark({ draftKey, legacyKey = draftKey }: { draftKey: string; legacyKey?: string }) {
  const written = useUiStore((state) => Boolean((state.drafts[draftKey] ?? state.drafts[legacyKey])?.trim()) || (state.fileLists[draftKey] ?? []).some((file) => file.included));
  const pictured = useImageDrafts((state) => (state.images[legacyKey]?.length ?? 0) > 0);
  if (!written && !pictured) return null;
  return <span role="img" title={t("sidebar.unsent")} aria-label={t("sidebar.unsent")} data-testid="unsent-mark"><Icon name="pencil" size={11} /> </span>;
}

function ThreadRow({ thread, folder, place, secondLine, usual, renaming, onRenaming, row, pinned, onTogglePin, actions, chosen, many, onChoose, onArchive, onOpenThread }: {
  thread: WorkspaceThread;
  folder: string;
  /** 폴더로 묶지 않은 목록에서 줄에 쓰는 폴더 이름이다. */
  place: string | null;
  /** 둘째 줄의 자리이다. 포인터가 목록 위에 있는 동안은 내용이 바뀌어도 자리를 지킨다. */
  secondLine: boolean;
  /** 폴더의 흔한 브랜치이다. 같은 것은 줄에 쓰지 않는다. */
  usual: string | null;
  /** false: not renaming. A string: start from an AI suggestion the person asked for. */
  renaming: boolean | string;
  onRenaming(threadId: string, renaming: boolean | string): void;
  row?: AttentionThread;
  pinned?: boolean;
  onTogglePin?(id: string): void;
  actions?: ThreadActions;
  /** 여러 개 고르기에서 고른 줄이다. */
  chosen: boolean;
  /** 둘 이상 골랐고 이 줄이 그 안에 있으면 보관할 수 있는 수이다. */
  many: number | null;
  onChoose(): void;
  onArchive(): void;
  onOpenThread(threadId: string): void;
}) {
  const open = useDesktopStore((state) => state.openThreadId === thread.id);
  const selected = useUiStore((state) => state.view === "thread") && open;
  const mark = useDesktopStore((state) => threadMark(thread, state));
  const turnActive = useDesktopStore((state) => archiveBlocked(thread.id, state));
  const endpoint = useDesktopStore((state) => state.connection?.endpoint ?? "");
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const setRenaming = (value: boolean | string) => onRenaming(thread.id, value);
  const closeMenu = useCallback(() => setMenu(null), []);
  const entry = useRef<HTMLButtonElement>(null);
  useReturnFocus(menu !== null || renaming !== false, entry);
  const reason = row?.group === "mine" || row?.group === "read" ? row.reason : null;
  const branch = !reason && thread.branch !== usual ? thread.branch : null;
  if (renaming && actions) {
    return (
      <li className="thread-row">
        <ThreadRenameInput key={typeof renaming === "string" ? renaming : "manual"} title={thread.title} candidate={actions.candidate(thread.id)} suggested={typeof renaming === "string" ? renaming : undefined}
          onCancel={() => setRenaming(false)} onSubmit={(name, candidate) => {
          setRenaming(false);
          if (actions.candidate(thread.id) !== candidate) return;
          actions.rename(thread.id, name).catch((cause: unknown) => toast(t("sidebar.renameFailed", { reason: failure(cause) })));
        }} />
      </li>
    );
  }
  return (
    <li className="thread-row">
      {menu && actions && (
        <ThreadMenu thread={thread} folder={folder} position={menu} onClose={closeMenu}
          pinned={pinned} onTogglePin={onTogglePin && (() => onTogglePin(thread.id))}
          onMarkUnread={() => actions.markUnread(thread.id)}
          codex={{ candidate: actions.candidate(thread.id), running: turnActive, many, onChoose, onArchive,
            canSuggestTitle: actions.canSuggestTitle(thread.id),
            onRename: () => setRenaming(true),
            onSuggestTitle: () => {
              toast(t("sidebar.titleSuggesting"));
              actions.suggestTitle(thread.id).then(
                (suggested) => suggested ? setRenaming(suggested) : toast(t("sidebar.titleSuggestFailed")),
                (cause: unknown) => toast(t("sidebar.titleSuggestFailedBecause", { reason: failure(cause) })));
            } }}
          onOpenFolder={() => openThreadFolder(folder)} />
      )}
      <button ref={entry} type="button" className={["thread", selected && "selected", chosen && "chosen"].filter(Boolean).join(" ")} aria-pressed={chosen || undefined} data-thread-id={thread.id} title={[thread.title, folder, thread.branch && t("common.branchNamed", { branch: thread.branch })].filter(Boolean).join("\n")} onClick={() => onOpenThread(thread.id)} data-testid="thread-entry"
        onContextMenu={actions ? (event) => { event.preventDefault(); setMenu({ x: event.clientX, y: event.clientY }); } : undefined}>
        <StatusMark mark={mark} />
        <span className="thread-text">
          <span className={mark === "unread" ? "thread-title unread" : "thread-title"}>
            {thread.forkedFromId && <span className="badge badge-fork" title={t("sidebar.forkedHint")} data-testid="fork-badge">{t("sidebar.forked")}</span>}
            {thread.title}
          </span>
          {secondLine && (
            <span className="thread-sub">
              {place && <span className="thread-folder">{place}</span>}
              {reason && <span className="thread-reason" title={reason} data-testid="thread-reason">{reason}</span>}
              {branch && <><Icon name="branch" size={11} /><span className="thread-branch">{branchLabel(branch)}</span></>}
            </span>
          )}
        </span>
        <span className="thread-age">
          {!selected && <UnsentMark draftKey={targetKey({ hostId: endpoint, worktree: folder, threadId: thread.id })} legacyKey={thread.id} />}
          {mark === "approval" ? (
            <span className="badge badge-warn" data-testid="approval-badge">
              {t("sidebar.approval")}
            </span>
          ) : mark === "question" ? (
            <span className="badge badge-warn" data-testid="question-badge">
              {t("sidebar.answer")}
            </span>
          ) : (
            relativeAge(thread.updatedAt, Date.now())
          )}
        </span>
      </button>
    </li>
  );
}

/** 계정 사용 한도 한 줄이다 (#2821). 서버가 준 창만 보인다. 받지 못했으면 이유만 짧게 쓴다. */
function AccountLimitsLine() {
  const { status, snapshot } = useAccountLimits();
  const windows = limitWindows(snapshot);
  if (status === "unknown" || status === "unsupported") return null;
  if (status === "unavailable" || windows.length === 0) {
    return <p className="account-limits muted" data-testid="account-limits">{t("sidebar.limitsUnknown")}</p>;
  }
  return (
    <p className="account-limits" data-testid="account-limits">
      {windows.map((window) => {
        const reset = resetLabel(window);
        return (
          <span key={windowLabel(window)} className={window.usedPercent >= 90 ? "limit-window limit-high" : "limit-window"}>
            {windowLabel(window)} {Math.round(window.usedPercent)}%{reset ? ` · ${t("sidebar.limitReset", { reset })}` : ""}
          </span>
        );
      })}
      <LimitResetButton className="subtle-button" />
    </p>
  );
}

interface RecentRows {
  hold: boolean;
  isRenaming(threadId: string): boolean;
}

/** 처음에 보이는 스레드의 수이다. 목록이 길면 아래의 폴더가 화면 밖으로 밀린다. 폴더가 적으면 밀릴 것이 없으므로 나누어 더 보인다. */
const THREADS_SHOWN = 20;
const threadsShown = (folders: number) => Math.max(5, Math.floor(THREADS_SHOWN / folders));

/**
 * 최근 스레드만 보인다. 열린 스레드와, 할 일이 있거나 안 읽었거나 일하거나 이름을 바꾸는 스레드는 오래되어도 보인다.
 * `count` 가 0 이면 접은 폴더이다: 그런 스레드만 남기고 나머지를 펴는 단추도 없다.
 * `hold` 인 동안은 한 번 보인 줄을 빼지 않는다: 빼면 아래의 줄이 포인터 밑으로 올라온다.
 */
function RecentThreads({ rows, count, hold, isRenaming, render }: RecentRows & { rows: readonly AttentionThread[]; count: number; render(row: AttentionThread): ReactNode }) {
  const openThreadId = useDesktopStore((state) => state.openThreadId);
  const openClaudeId = remoteHostStore(CLAUDE_HOST)((state) => state.openThreadId);
  const [all, setAll] = useState(false);
  const shown = useRef<ReadonlySet<string>>(new Set());
  const recent = rows.filter((row, index) => index < count || row.group !== "rest" || row.thread.id === openThreadId || row.thread.id === openClaudeId || isRenaming(row.thread.id)
    || (hold && shown.current.has(row.thread.id)));
  useEffect(() => { shown.current = new Set(recent.map((row) => row.thread.id)); });
  return (
    <>
      <ul>{(all ? rows : recent).map(render)}</ul>
      {count > 0 && recent.length < rows.length && (
        <button type="button" className="empty-row subtle-button" aria-expanded={all} onClick={() => setAll(!all)} data-testid="threads-show-all">
          {all ? t("common.collapse") : t("sidebar.showAll", { total: rows.length })}
        </button>
      )}
    </>
  );
}

/** 에이전트의 빌드 한 번이 몇 GB 를 쓴다. 이보다 적으면 말한다. */
const LOW_DISK_BYTES = 5 * 1024 ** 3;
const DISK_READ_MS = 60_000;

/** 남은 공간이 적을 때만 있는 한 줄이다. 다 차면 대화와 설정을 저장하지 못한다. */
function LowDiskLine() {
  const cwd = useShownFolder();
  const [space, setSpace] = useState<FreeSpace | null>(null);
  useEffect(() => {
    let live = true, reading = false;
    // 한 번에 하나만 묻는다: 늦은 답이 새 답을 덮지 않는다.
    const read = () => {
      if (reading) return;
      reading = true;
      void window.akra.freeSpace(cwd).then((now) => { if (live) setSpace(now); }, () => undefined).finally(() => { reading = false; });
    };
    read();
    const timer = window.setInterval(read, DISK_READ_MS);
    window.addEventListener("focus", read);
    return () => { live = false; window.clearInterval(timer); window.removeEventListener("focus", read); };
  }, [cwd]);
  if (!space || space.free >= LOW_DISK_BYTES) return null;
  return <p className="account-limits" role="status" title={t("sidebar.lowDiskHint")} data-testid="low-disk">
    <span className="limit-window limit-high">{t("sidebar.lowDisk", { drive: space.drive || t("sidebar.disk"), free: (space.free / 1024 ** 3).toFixed(1) })}</span>
  </p>;
}

type Grouping = "project" | "status";
const GROUPING = "akra:sidebar:grouping";

/** 고른 묶기는 앱을 다시 열어도 그대로이다. */
function storedGrouping(): Grouping {
  try { return localStorage.getItem(GROUPING) === "status" ? "status" : "project"; } catch { return "project"; }
}

const FOLDED = "akra:sidebar:folded:";

/** 접은 폴더는 앱을 다시 열어도 접혀 있다. 저장하지 못하면 이 창에서만 접힌다. */
function useFolded(cwd: string): [boolean, () => void] {
  const [folded, setFolded] = useState(() => {
    try { return localStorage.getItem(FOLDED + cwd) === "true"; } catch { return false; }
  });
  return [folded, () => {
    setFolded(!folded);
    try {
      if (folded) localStorage.removeItem(FOLDED + cwd);
      else localStorage.setItem(FOLDED + cwd, "true");
    } catch { /* 이 창에서만 바뀐다. */ }
  }];
}

function FolderSection({ section, parent, rows, count, connected, recentRows, render }: {
  section: ProjectSection;
  /** 이름이 같은 묶음이 또 있을 때 그것과 구별하는 위 폴더이다. */
  parent: string | undefined;
  rows: readonly AttentionThread[];
  count: number;
  connected: boolean;
  recentRows: RecentRows;
  render(row: AttentionThread): ReactNode;
}) {
  const [folded, toggleFolded] = useFolded(section.id);
  const open = !folded;
  return (
    <section className="project">
      <header className="project-header" title={section.cwd}>
        <button type="button" className="project-name" onClick={toggleFolded} aria-expanded={open} data-testid="project-toggle">
          <Icon name={open ? "chevronDown" : "chevronRight"} size={12} />
          <Icon name="folder" size={14} />
          <span>{folderName(section.cwd)}</span>
          {parent && <span className="project-parent">{parent}</span>}
        </button>
        {section.startCwd !== null && <button type="button" className="icon-button" title={t("sidebar.newThreadHere")} onClick={() => showHome(section.startCwd!)} disabled={!connected} data-testid="new-thread">
          <Icon name="plus" size={14} />
        </button>}
      </header>
      {/* 접을 때 새로 그린다. 그러지 않으면 목록 위에 있는 포인터가 접은 줄을 붙잡는다 (`hold`). */}
      <RecentThreads key={String(open)} rows={rows} count={open ? count : 0} {...recentRows} render={render} />
      {open && rows.length === 0 && <p className="empty-row">{t("sidebar.allPinned")}</p>}
    </section>
  );
}

/** 이보다 뒤에 있고 30일 넘게 쓰지 않은 프로젝트는 한 줄로 모은다. */
const PROJECTS_SHOWN = 10;
const QUIET_SECONDS = 30 * 86_400;

/** 최근에 쓴 프로젝트를 보인다. 볼 일이 있거나 연 스레드의 프로젝트는 오래되어도 보인다. `hold` 의 뜻은 `RecentThreads` 와 같다. */
function RecentProjects({ sections, recentRows: { hold, isRenaming }, rowsOf, render }: {
  sections: readonly ProjectSection[]; recentRows: RecentRows;
  rowsOf(section: ProjectSection): AttentionThread[]; render(section: ProjectSection, rows: AttentionThread[]): ReactNode;
}) {
  const openThreadId = useDesktopStore((state) => state.openThreadId);
  const [all, setAll] = useState(false);
  const shown = useRef<ReadonlySet<string>>(new Set());
  const since = Date.now() / 1000 - QUIET_SECONDS;
  const listed = sections.map((section) => ({ section, rows: rowsOf(section) }));
  const recent = listed.filter(({ section, rows }, index) => index < PROJECTS_SHOWN || (hold && shown.current.has(section.id))
    || rows.some(({ thread, group }) => thread.updatedAt > since || group !== "rest" || thread.id === openThreadId || isRenaming(thread.id)));
  useEffect(() => { shown.current = new Set(recent.map(({ section }) => section.id)); });
  return (
    <>
      {(all ? listed : recent).map(({ section, rows }) => render(section, rows))}
      {recent.length < listed.length && (
        <button type="button" className="empty-row subtle-button project" title={t("sidebar.oldProjectHint")} aria-expanded={all} onClick={() => setAll(!all)} data-testid="projects-show-all">
          {all ? t("sidebar.oldProjectsHide") : t("sidebar.oldProjectsShow", { total: listed.length - recent.length })}
        </button>
      )}
    </>
  );
}

type DotRow = { paused: boolean; status: string; messagingRoomId: string | null };

/** dot 줄의 표시이다: 답을 만드는 중이면 진행, 안 본 답이 있으면 안 읽음이다. */
function dotRowMark(dot: DotRow, live: Record<string, { connected: boolean; working: boolean }>, unread: readonly string[]): ThreadMark {
  const room = dot.messagingRoomId;
  if (room !== null && live[room]?.connected && live[room].working) return "running";
  return room !== null && unread.includes(room) ? "unread" : "idle";
}

/** dot 줄 오른쪽의 짧은 글이다. 평소에는 비운다: 이름만 보이는 편이 깔끔하다. */
function dotRowNote(dot: DotRow, mark: ThreadMark): string {
  if (dot.paused) return t("common.paused");
  return mark === "running" ? t("sidebar.answering") : "";
}

function RemoteThreadRow({ thread, mark = "idle", selected, onOpen, testId, title, folder, reason, wholeReason = false, draftKey, menu }: { draftKey: string; thread: WorkspaceThread; mark?: ThreadMark; selected: boolean; onOpen(): void; testId: string; title: string; folder?: string | undefined; reason?: string | null | undefined; wholeReason?: boolean;
  /** 파일이 이 PC 에 있는 대화의 메뉴이다. 없으면 오른쪽 클릭에 아무 일도 하지 않는다. */
  menu?: { folder: string; pinned: boolean; onTogglePin(): void; onMarkUnread(): void; onCopyId(): void } | undefined }) {
  const [position, setPosition] = useState<{ x: number; y: number } | null>(null);
  const closeMenu = useCallback(() => setPosition(null), []);
  const entry = useRef<HTMLButtonElement>(null);
  useReturnFocus(position !== null, entry);
  return (
    <li className="thread-row">
      {menu && position && <ThreadMenu thread={thread} position={position} onClose={closeMenu} {...menu} onOpenFolder={() => openThreadFolder(menu.folder)} />}
      <button ref={entry} type="button" className={selected ? "thread selected" : "thread"} onClick={onOpen} title={title} data-testid={testId}
        onContextMenu={menu ? (event) => { event.preventDefault(); setPosition({ x: event.clientX, y: event.clientY }); } : undefined}>
        <StatusMark mark={mark} />
        <span className="thread-text">
          <span className="thread-title">{thread.title}</span>
          {thread.execution && <span className="thread-sub" data-testid="remote-thread-execution">{executionText(thread.execution)}</span>}
          {folder && <span className="thread-sub">{menu?.pinned && <span className="badge badge-fork" data-testid="remote-pinned">{t("common.pinned")}</span>}{reason === undefined ? folder : <><span className="thread-folder">{folder}</span>{reason && <span className={wholeReason ? "thread-reason whole" : "thread-reason"} title={reason} data-testid="thread-reason">{reason}</span>}</>}</span>}
        </span>
        <span className="thread-age">{!selected && <UnsentMark draftKey={draftKey} />}{relativeAge(thread.updatedAt, Date.now())}</span>
      </button>
    </li>
  );
}

type Pins = ReturnType<typeof useThreadPins>;

/** Claude Code 의 대화이다. `mixed` 이면 Codex 의 대화와 함께 놓은 줄이다: 앱의 이름과, 사람이 볼 이유를 쓴다. */
function ClaudeThreadRow({ row: { thread, mark, group, reason }, mixed = false, pins, parents, onOpenThread, onReadSessionId }: {
  row: AttentionThread; mixed?: boolean; pins: Pins; parents: ReadonlyMap<string, string>; onOpenThread(host: string, threadId: string): void; onReadSessionId: ReadSessionId;
}) {
  const useStore = remoteHostStore(CLAUDE_HOST);
  const open = useStore((state) => state.openThreadId === thread.id);
  const connected = useStore((state) => state.connection?.phase === "connected");
  const showing = useUiStore((state) => state.view === "remote" && state.remoteHost === CLAUDE_HOST);
  const shownReason = group === "mine" || group === "read" ? reason : null;
  // "터미널에서 승인 대기" 는 Claude 에만 있으므로 앱의 이름을 쓰지 않는다. 답할 곳이므로 자르지 않는다.
  const inTerminal = useStore((state) => state.terminals?.[thread.id] === mark) && shownReason !== null;
  const endpoint = useStore((state) => state.connection?.endpoint ?? "");
  const copyId = () => void onReadSessionId(CLAUDE_HOST, thread.id)
    .then((id) => copyText(id, t("sidebar.idCopied")))
    .catch((cause: unknown) => toast(t("sidebar.idCopyFailed", { reason: failure(cause) }), copyId, t("common.retry")));
  return <RemoteThreadRow thread={thread} mark={mark} selected={showing && open} onOpen={() => onOpenThread(CLAUDE_HOST, thread.id)} testId="remote-thread-entry" draftKey={remoteComposerKey(endpoint, CLAUDE_HOST, thread.id)}
    folder={mixed && !inTerminal ? claudePlace(thread.cwd, parents) : placeName(thread.cwd, parents)} reason={mixed ? shownReason : undefined} wholeReason={inTerminal} title={`${thread.title}\n${thread.cwd}`}
    menu={connected ? { folder: thread.cwd, pinned: pins.pinned.has(thread.id), onMarkUnread: () => useStore.getState().markThreadUnread(thread.id),
      onCopyId: copyId,
      onTogglePin: () => void pins.toggle(thread.id).catch((error: unknown) => toast(t("sidebar.pinFailed", { reason: failure(error) }))) } : undefined} />;
}

/** 원격 호스트의 저장소에서 사이드바의 두 구역이 쓰는 값을 읽는다. */
function useRemoteHost(host: string) {
  const useStore = remoteHostStore(host);
  const phase = useStore((state) => state.connection?.phase ?? "connecting");
  const problem = useStore((state) => (state.connection?.phase === "connected" ? state.sessionError : (state.connection?.detail ?? null)));
  const folders = useStore((state) => state.folders);
  const openThreadId = useStore((state) => state.openThreadId);
  const endpoint = useStore((state) => state.connection?.endpoint ?? "");
  const showing = useUiStore((state) => state.view === "remote" && state.remoteHost === host);
  const threads = useMemo(() => folders.flatMap((folder) => folder.threads.map((thread) => ({ ...thread, cwd: folder.cwd }))).sort((left, right) => right.updatedAt - left.updatedAt), [folders]);
  return { useStore, phase, problem, threads, openThreadId, endpoint, showing };
}

/**
 * Dots 구역이다 (D-19). dot 은 사용자의 비서이다: 누르면 대화가 옆 칸에 열리고, 보던 화면은 그대로 남는다. 다시
 * 누르면 닫힌다. 그 dot 의 창이 따로 떠 있으면 그 창을 앞으로 가져온다. 사용자가 만든 클라우드 스레드와는 다른
 * 것이므로 구역을 따로 둔다. dot 이 만든 작업 대화는 접어 둔다.
 */
function DotsSection({ host, onOpenThread }: { host: string; onOpenThread(host: string, threadId: string): void }) {
  const { useStore, phase, threads, openThreadId, endpoint, showing } = useRemoteHost(host);
  const [open, setOpen] = useState(true);
  const [workOpen, setWorkOpen] = useState(false);
  const dots = useStore((state) => state.dots);
  const dotLive = useStore((state) => state.dotLive);
  const dotUnreadRooms = useStore((state) => state.dotUnreadRooms);
  const shownDotId = useUiStore((state) => {
    const dock = state.dotDock;
    return dock !== null && isDotDockVisible(state, host, dock.dotId) ? dock.dotId : null;
  });
  const toggleDot = (dotId: string) => {
    if (shownDotId === dotId) {
      closeDot();
      return;
    }
    window.akra.dots.hasWindow(host, dotId).then(
      (inWindow) => (inWindow ? void window.akra.dots.openWindow(host, dotId) : showDot(host, dotId)),
      () => showDot(host, dotId),
    );
  };
  const agentThreads = useMemo(() => threads.filter((thread) => thread.agentThread === true), [threads]);
  if (dots.length === 0 && agentThreads.length === 0) return null;
  return (
    <section className="project" data-testid="dots-section">
      <header className="project-header" title={t("sidebar.myCloudAgents")}>
        <button type="button" className="project-name" onClick={() => setOpen(!open)} aria-expanded={open}>
          <Icon name={open ? "chevronDown" : "chevronRight"} size={12} />
          <Icon name="sparkle" size={14} />
          <span>Dots</span>
        </button>
        {phase !== "connected" && <span className="connection">{PHASE_LABEL[phase]}</span>}
      </header>
      {open && (
        <ul data-testid="remote-dots">
          {dots.map((dot) => {
            const mark = dotRowMark(dot, dotLive, dotUnreadRooms);
            return (
              <li className="thread-row" key={dot.id}>
                <button type="button" className={shownDotId === dot.id ? "thread selected dot-entry" : "thread dot-entry"} title={t("sidebar.dotToggle", { name: dot.displayName })} onClick={() => toggleDot(dot.id)} aria-pressed={shownDotId === dot.id} data-testid="remote-dot-entry">
                  <DotAvatar name={dot.displayName} size={22} />
                  <span className="thread-text">
                    <span className="thread-title">{dot.displayName}</span>
                  </span>
                  {mark === "unread" && <span className="badge badge-warn" data-testid="dot-unread">{t("sidebar.newAnswer")}</span>}
                  {mark !== "unread" && <span className="thread-age">{dotRowNote(dot, mark)}</span>}
                </button>
              </li>
            );
          })}
          {agentThreads.length > 0 && (
            <li className="thread-row">
              <button type="button" className="thread" onClick={() => setWorkOpen(!workOpen)} aria-expanded={workOpen} title={t("sidebar.dotWorkThreadHint")} data-testid="dot-work-toggle">
                <Icon name={workOpen ? "chevronDown" : "chevronRight"} size={12} />
                <span className="thread-text">
                  <span className="thread-title muted">{t("sidebar.dotWorkThread")}</span>
                </span>
                <span className="thread-age">{agentThreads.length}</span>
              </button>
            </li>
          )}
          {workOpen &&
            agentThreads.map((thread) => (
              <RemoteThreadRow key={thread.id} thread={thread} selected={showing && openThreadId === thread.id} onOpen={() => onOpenThread(host, thread.id)} testId="remote-agent-thread-entry" draftKey={remoteComposerKey(endpoint, host, thread.id)} title={t("sidebar.dotWorkThreads")} />
            ))}
        </ul>
      )}
    </section>
  );
}

/**
 * ChatGPT 구역이다 (plan 25). 사용자의 ChatGPT 개인 대화를 최신 것부터 보인다. 누르면 읽기 전용 대화가 옆 칸에
 * 열리고, 다시 누르면 닫힌다. dot 과 같은 옆 칸을 쓴다. chats 가 없는 Gateway 이면 구역을 숨긴다. 읽지 못했거나
 * 낡은 목록이면(조회 제한 등) 이유를 보이고, 머리줄의 단추로 다시 읽는다. 자동으로 다시 읽지 않는다: 요청이 제한을 늘린다.
 */
function ChatsSection({ host, onReload }: { host: string; onReload(host: string): void }) {
  const { useStore, phase } = useRemoteHost(host);
  const [open, setOpen] = useState(true);
  const chats = useStore((state) => state.chats);
  const available = useStore((state) => state.chatsAvailable);
  const problem = useStore((state) => state.chatsProblem);
  const shownChatId = useUiStore((state) => (state.chatDock?.host === host ? state.chatDock.chatId : null));
  const toggleChat = (chatId: string) => (shownChatId === chatId ? closeChat() : showChat(host, chatId));
  // chats 가 없는 Gateway 에서만 숨긴다. 빈 목록에는 머리줄과 다시 읽기 단추를 남긴다: 새 대화를 읽을 수 있다.
  if (!available && problem === null) return null;
  return (
    <section className="project" data-testid="chats-section">
      <header className="project-header" title={t("sidebar.chatgptChats")}>
        <button type="button" className="project-name" onClick={() => setOpen(!open)} aria-expanded={open}>
          <Icon name={open ? "chevronDown" : "chevronRight"} size={12} />
          <Icon name="message" size={14} />
          <span>ChatGPT</span>
        </button>
        {phase !== "connected" && <span className="connection">{PHASE_LABEL[phase]}</span>}
        <button type="button" className="icon-button" title={t("sidebar.chatgptRefresh")} aria-label={t("sidebar.chatgptRefresh")} onClick={() => onReload(host)} disabled={phase !== "connected"} data-testid="chats-reload">
          <Icon name="refresh" size={14} />
        </button>
      </header>
      {open && problem && (
        <p className="empty-row error" data-testid="chats-problem">
          {problem}
        </p>
      )}
      {open && !problem && chats.length === 0 && <p className="empty-row">{t("sidebar.noConversations")}</p>}
      {open && (
        <ul data-testid="remote-chats">
          {chats.map((chat) => (
            <li className="thread-row" key={chat.id}>
              <button type="button" className={shownChatId === chat.id ? "thread selected" : "thread"} title={t("sidebar.chatgptToggle", { title: chat.title })} onClick={() => toggleChat(chat.id)} aria-pressed={shownChatId === chat.id} data-testid="remote-chat-entry">
                <StatusMark mark="idle" />
                <span className="thread-text">
                  <span className="thread-title">{chat.title}</span>
                </span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

/**
 * 원격 호스트(plan 25)의 클라우드 스레드 구역이다. 사용자가 만든 클라우드 스레드를 최근 것부터 보인다. 읽기 전용이다.
 * 원격의 작업 폴더는 이 컴퓨터에 없으므로 폴더로 묶지 않는다.
 */
/** `onStartThread` 가 있으면 사용자가 제한된 쓰기를 허용한 호스트이다 (plan 37 A2): 새 대화를 만들 수 있다. */
type StartRemoteThread = (host: string, toolHost?: string | null) => Promise<void>;
type ReadSessionId = (host: string, threadId: string) => Promise<string>;
type LoadToolHosts = (host: string) => Promise<ToolHostList> | undefined;

/**
 * 새 대화의 tool host 선택이다 (plan 38 §5.2). thread 를 만든 뒤에는 바꾸지 않는다. "" 는 도구 없음이다.
 * 연결마다 목록을 다시 읽는다. 그 목록이 오기 전 (`loading`) 에는 새 대화를 만들지 않는다: 지난 연결의 선택이나 shim 의
 * 기본값으로 보내지 않는다. `none` 은 tool host 를 모르는 host 이다.
 */
function useToolHostChoice(host: string, connected: boolean, load?: LoadToolHosts) {
  const [status, setStatus] = useState<"none" | "loading" | "ready" | "failed">(load ? "loading" : "none");
  const [list, setList] = useState<ToolHostList | null>(null);
  // null until the first list. A later list (reconnect) keeps the user's choice while it is still listed.
  const [chosen, setChosen] = useState<string | null>(null);
  useEffect(() => {
    if (!connected) {
      setStatus((current) => current === "none" ? "none" : "loading");
      return;
    }
    const request = load?.(host);
    if (!request) {
      setStatus("none");
      return;
    }
    let current = true;
    setStatus("loading");
    request.then((value) => {
      if (!current) return;
      setList(value);
      setChosen((previous) => previous === "" || (previous !== null && value.hosts.some((choice) => choice.id === previous))
        ? previous : value.defaultToolHost ?? "");
      setStatus("ready");
    }, () => { if (current) setStatus("failed"); });
    return () => { current = false; };
  }, [host, connected, load]);
  /** `thread/start` 의 `akraToolHost` 이다. 목록을 읽지 못했으면 null (도구 없음) 이다. undefined 는 보내지 않는다. */
  const toolHost = status === "ready" ? chosen || null : status === "failed" ? null : undefined;
  return { status, list: status === "ready" ? list : null, chosen: chosen ?? "", setChosen, toolHost };
}

/** 처음에 보이는 대화의 수이다. 목록이 길면 아래의 로컬 프로젝트가 화면 밖으로 밀린다. */
const REMOTE_THREADS_SHOWN = 5;

/** Claude Code 구역의 줄이다. `mixed` 이면 상태로 묶은 목록에 놓였으므로 구역에는 머리줄만 남긴다. */
interface ClaudeList { rows: readonly AttentionThread[]; pins: Pins; parents: ReadonlyMap<string, string>; mixed: boolean }

function RemoteSection({ host, claudeList, onOpenThread, onStartThread, onLoadToolHosts, onReload, onReadSessionId }: { host: string; claudeList?: ClaudeList | undefined; onOpenThread(host: string, threadId: string): void; onStartThread?: StartRemoteThread; onLoadToolHosts?: LoadToolHosts; onReload(host: string): Promise<void>; onReadSessionId: ReadSessionId }) {
  const { useStore, phase, problem, threads, openThreadId, endpoint, showing } = useRemoteHost(host);
  const marks = useThreadMarks(useStore);
  const [open, setOpen] = useState(true);
  const [starting, setStarting] = useState(false);
  const [all, setAll] = useState(false);
  const [reloading, setReloading] = useState(false);
  const poc = host === "chatgpt-poc";
  const claude = host === CLAUDE_HOST;
  const toolHosts = useToolHostChoice(host, phase === "connected" && !!onStartThread, onLoadToolHosts);
  const cloudThreads = useMemo(() => threads.filter((thread) => thread.agentThread !== true), [threads]);
  const groups = useMemo(() => executionGroups(cloudThreads), [cloudThreads]);
  const row = (thread: WorkspaceThread & { cwd: string }) => (
    <RemoteThreadRow key={thread.id} thread={thread} mark={threadMark(thread, marks)} selected={showing && openThreadId === thread.id} onOpen={() => onOpenThread(host, thread.id)} testId="remote-thread-entry" draftKey={remoteComposerKey(endpoint, host, thread.id)}
      title={onStartThread ? t("sidebar.remoteThread", { host }) : t("sidebar.cloudThread")} />
  );
  const rows = claudeList ? claudeList.rows.map((each) => ({ id: each.thread.id, node: <ClaudeThreadRow key={each.thread.id} row={each} pins={claudeList.pins} parents={claudeList.parents} onOpenThread={onOpenThread} onReadSessionId={onReadSessionId} /> }))
    : groups.ungrouped.map((thread) => ({ id: thread.id, node: row(thread) }));
  const isPinned = ({ id }: { id: string }) => claudeList?.pins.pinned.has(id) ?? false;
  const others = rows.filter((each) => !isPinned(each));
  const listed = open && !claudeList?.mixed;
  const access = onStartThread ? t("sidebar.limitedWrites") : t("common.readOnly");
  return (
    <section className={poc ? "project poc-project" : "project"} data-testid="remote-host" data-host={host}>
      <header className="project-header" title={t("sidebar.gatewayHost", { host, access })}>
        <button type="button" className="project-name" onClick={() => setOpen(!open)} aria-expanded={listed} disabled={claudeList?.mixed}>
          {!claudeList?.mixed && <Icon name={open ? "chevronDown" : "chevronRight"} size={12} />}
          <Icon name="globe" size={14} />
          <span className="project-fixed">{poc ? "ChatGPT PoC" : host === "cloud" ? t("common.cloud") : claude ? "Claude Code" : host}</span>
          <span className="project-note">{access}</span>
        </button>
        {claude && (
          <button type="button" className="icon-button" title={t("sidebar.claudeRefreshHint")} aria-label={t("sidebar.claudeRefresh")} disabled={phase !== "connected" || reloading}
            onClick={() => { setReloading(true); void onReload(host).finally(() => setReloading(false)); }} data-testid="remote-reload">
            <Icon name="refresh" size={14} />
          </button>
        )}
        {onStartThread && (
          <button type="button" className={poc ? "poc-new" : "icon-button"} title={claude ? t("sidebar.claudeNewHint") : t("sidebar.remoteNew", { host })} aria-label={t("sidebar.remoteNew", { host })} disabled={phase !== "connected" || starting || toolHosts.status === "loading"}
            onClick={() => { setStarting(true); void onStartThread(host, toolHosts.toolHost).finally(() => setStarting(false)); }} data-testid="remote-new-thread">
            <Icon name="plus" size={14} />{poc && (starting ? t("sidebar.creating") : t("sidebar.newConversation"))}
          </button>
        )}
        {/* 연결됐을 때는 점만 보인다. 글자는 화면 읽기 프로그램에만 준다. 좁은 머리줄에서 "읽기 전용"과 겹치지 않는다. */}
        <span className="connection connection-compact" title={t("sidebar.hostState", { state: PHASE_LABEL[phase] })}>
          <span className={`connection-dot connection-${phase}`} />
          <span className={phase === "connected" ? "visually-hidden" : undefined} data-testid="remote-phase">
            {PHASE_LABEL[phase]}
          </span>
        </span>
      </header>
      {open && onStartThread && toolHosts.list && toolHosts.list.hosts.length > 0 && (
        <label className="poc-host-picker" title={t("sidebar.toolHostHint")}>
          {t("sidebar.toolHost")}{" "}
          <select value={toolHosts.chosen} onChange={(event) => toolHosts.setChosen(event.target.value)} data-testid="remote-tool-host">
            <option value="">{t("common.noTools")}</option>
            {toolHosts.list.hosts.map((choice) => <option key={choice.id} value={choice.id}>{toolHostText(choice)}</option>)}
          </select>
        </label>
      )}
      {open && onStartThread && toolHosts.status === "failed" && (
        <p className="empty-row" data-testid="remote-tool-host-failed">{t("sidebar.toolHostsFailed")}</p>
      )}
      {(open || claudeList?.mixed) && problem && <p className="empty-row error">{problem}</p>}
      {listed && !problem && phase === "connected" && cloudThreads.length === 0 && <p className="empty-row">{t("sidebar.noConversations")}</p>}
      {listed && (
        <ul>
          {[...rows.filter(isPinned), ...(all ? others : others.slice(0, REMOTE_THREADS_SHOWN))].map(({ node }) => node)}
        </ul>
      )}
      {listed && others.length > REMOTE_THREADS_SHOWN && (
        <button type="button" className="empty-row subtle-button" onClick={() => setAll(!all)} data-testid="remote-show-all">
          {all ? t("common.collapse") : t("sidebar.showAll", { total: groups.ungrouped.length })}
        </button>
      )}
      {open && groups.remote.map((group) => (
        <div key={group.id} data-testid="remote-execution-group" data-tool-host={group.id}>
          <p className="empty-row">{group.title}</p>
          <ul>{group.threads.map(row)}</ul>
        </div>
      ))}
    </section>
  );
}

export function Sidebar({ onOpenThread, onOpenRemoteThread, onStartRemoteThread, onLoadToolHosts, onReloadChats, onReloadRemoteThreads, onReadSessionId, threadActions }: {
  onOpenThread(threadId: string): void;
  onOpenRemoteThread(host: string, threadId: string): void;
  /** 쓰기를 허용한 원격 호스트에 새 대화를 만든다 (plan 37 A2). `toolHost` 는 plan 38 의 선택이다. */
  onStartRemoteThread?: StartRemoteThread;
  /** tool host 를 고를 수 있는 host 의 목록이다 (plan 38). 없으면 선택을 보이지 않는다. */
  onLoadToolHosts?: LoadToolHosts;
  onReloadChats(host: string): void;
  onReloadRemoteThreads(host: string): Promise<void>;
  /** `claude --resume` 이 받는 id 이다. 첫 턴이 바꾸므로 쓸 때마다 읽는다. */
  onReadSessionId: ReadSessionId;
  /** 로컬 스레드의 이름 바꾸기·보관이다 (#2841). 없으면 메뉴를 보이지 않는다. */
  threadActions?: ThreadActions;
}) {
  const [archived, setArchived] = useState<readonly WorkspaceThread[]>([]);
  /** 보관하거나 되돌리는 중이다. */
  const [moving, setMoving] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  /** 보관하거나 되돌린 스레드와, 그 줄이 있던 자리이다. */
  const moved = useRef<{ id: string; at: number } | null>(null);
  // 보관한 줄은 사라지고 누른 단추는 꺼져서 포커스가 갈 곳이 없다. 키보드로 이어서 할 수 있게 그 자리의 줄로 옮긴다.
  useEffect(() => {
    if (moving > 0 || !moved.current) return;
    const { id, at } = moved.current;
    moved.current = null;
    if (document.activeElement && document.activeElement !== document.body) return;
    const left = [...list.current?.querySelectorAll<HTMLElement>("[data-thread-id]") ?? []];
    (left.find((row) => row.dataset.threadId === id) ?? left[Math.min(Math.max(at, 0), left.length - 1)])?.focus({ preventScroll: true });
  }, [moving]);
  const { chosen, choose, clear, drop, listProps } = useThreadChoice();
  const [grouping, setGrouping] = useState(storedGrouping);
  const listed = useDesktopStore((state) => state.folders);
  // 원격 구역은 사용자가 켰고 Gateway 에 원격 호스트가 있을 때만 보인다.
  const remoteAgents = useUiStore((state) => state.remoteAgents);
  const remoteHosts = useDesktopStore(remoteHostKey);
  const accountHost = accountServiceHost(remoteAgents, remoteHosts);
  // 쓰기를 허용한 호스트는 Dots 를 꺼도 보인다 (plan 37 A2). Dots 와 ChatGPT 대화 구역은 Dots 를 켤 때만이다.
  const writeHosts = useUiStore((state) => state.remoteWriteHosts);
  const sectionHosts = useMemo(() => shownRemoteHosts(remoteAgents, writeHosts, remoteHosts), [remoteAgents, writeHosts, remoteHosts]);
  const connection = useDesktopStore((state) => state.connection);
  const codexVersion = useDesktopStore((state) => state.gateway?.codexVersion ?? null);
  const versionNote = codexVersionNote(useDesktopStore((state) => state.versionCheck));
  const marks = useThreadMarks();
  const items = useFleetItems();
  const recent = useMemo(() => attentionThreads(listed, marks, items), [listed, marks, items]);
  // 상태로 묶으면 두 앱의 대화를 함께 놓는다. 할 일은 어느 앱의 것이든 같은 묶음에 있어야 한다.
  const claudeRows = useClaudeRows();
  const parents = useFolderParents();
  const claudePins = useThreadPins(CLAUDE_HOST, claudeRows);
  const both = useMemo(() => [...recent, ...claudeRows].sort((left, right) => right.thread.updatedAt - left.thread.updatedAt), [recent, claudeRows]);
  // 누르려는 순간에 줄이 바뀌지 않도록, 포인터가 목록 위에 있으면 순서를 지킨다 (현황판과 같다).
  const [frozen, setFrozen] = useState<{ folders: string[]; threads: string[]; tall: Set<string>; groups: Map<string, AttentionThread["group"]> } | null>(null);
  const folders = useMemo(() => (frozen ? [...listed].sort(inOrder(frozen.folders, folder => folder.cwd)) : listed), [frozen, listed]);
  const sections = useMemo(() => projectSections(folders), [folders]);
  const rows = useMemo(() => (frozen ? [...recent].sort(inOrder(frozen.threads, row => row.thread.id)) : recent), [frozen, recent]);
  const { pinned, toggle } = useThreadPins(connection?.endpoint ?? null, rows, threadActions?.pin);
  const togglePin = (id: string) => void toggle(id).catch((error: unknown) => toast(t("sidebar.pinFailed", { reason: failure(error) })));
  const mixed = grouping === "status";
  const shownRows = useMemo(() => !mixed ? rows : frozen ? [...both].sort(inOrder(frozen.threads, row => row.thread.id)) : both, [mixed, rows, both, frozen]);
  const isPinned = ({ thread: { id } }: AttentionThread) => pinned.has(id) || claudePins.pinned.has(id);
  const pinnedRows = shownRows.filter(isPinned);
  const chosenRows = rows.filter(row => chosen.has(row.thread.id));
  // "보관한 스레드"나 다른 창에서 되돌린 것은 알리지 않는다.
  const stillArchived = archived.filter(thread => !rows.some(row => row.thread.id === thread.id));
  const chosenRunning = useDesktopStore((state) => chosenRows.filter(row => archiveBlocked(row.thread.id, state)).length);
  /** 하나씩 보낸다. 실패한 것은 돌려주고 나머지는 계속한다. */
  const move = async (threads: readonly WorkspaceThread[], send: (id: string) => Promise<void>, problem: (count: number) => string) => {
    const left: WorkspaceThread[] = [];
    let cause: unknown;
    const id = threads[0]?.id;
    if (id) moved.current = { id, at: [...list.current?.querySelectorAll<HTMLElement>("[data-thread-id]") ?? []].findIndex((row) => row.dataset.threadId === id) };
    setMoving((count) => count + 1);
    for (const thread of threads) await send(thread.id).catch((error: unknown) => { left.push(thread); cause = error; });
    setMoving((count) => count - 1);
    if (left.length > 0) toast(`${problem(left.length)}: ${failure(cause)}`);
    return left;
  };
  const archive = async (targets: readonly AttentionThread[]) => {
    // 고른 것을 보관하는 동안 메뉴에서 또 시켜도 두 번 보내지 않는다.
    if (!threadActions || (moving > 0 && targets === chosenRows)) return;
    const threads = targets.map(row => row.thread).filter(thread => !archiveBlocked(thread.id, useDesktopStore.getState()));
    const left = await move(threads, threadActions.archive, (count) => count > 1 ? t("sidebar.archiveFailedCount", { count }) : t("sidebar.archiveFailed"));
    const done = threads.filter(thread => !left.includes(thread));
    if (done.length > 0) setArchived(done);
    // 그동안 새로 고른 것은 남긴다. 실패한 것도 남겨 다시 시킬 수 있게 한다.
    drop(targets.map(row => row.thread.id).filter(id => !left.some(thread => thread.id === id)));
  };
  // 줄이 아니라 여기에 둔다: AI 제목 후보를 기다리는 동안 그 줄이 짧은 목록에서 빠질 수 있다.
  const [renames, setRenames] = useState<Readonly<Record<string, boolean | string>>>({});
  const setRenaming = useCallback((id: string, value: boolean | string) => setRenames((current) => ({ ...current, [id]: value })), []);
  // F2 는 포커스가 있는 줄의 이름을 바꾼다. 없으면 열린 스레드의 줄이다. 줄이 보이지 않으면 바꿀 칸도 없다.
  // 이름 칸이 줄을 대신하므로, 누르고 있거나 다시 누른 F2 가 열린 스레드로 옮겨 가지 않게 한다.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "F2" || list.current?.querySelector(".thread-rename") || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey || !threadActions || useDesktopStore.getState().connection?.phase !== "connected"
        || document.querySelector("dialog:modal") || (event.target instanceof Element && event.target.closest(".terminal-body"))) return;
      const row = document.activeElement?.closest<HTMLElement>("[data-thread-id]") ?? list.current?.querySelector<HTMLElement>(".thread.selected[data-thread-id]");
      if (!row?.dataset.threadId || !row.checkVisibility()) return;
      event.preventDefault();
      setRenaming(row.dataset.threadId, true);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [threadActions, setRenaming]);
  const freeze = () => setFrozen({ folders: listed.map(folder => folder.cwd), threads: both.map(row => row.thread.id),
    tall: new Set(recent.filter(row => needsSecondLine(row, usual.get(row.thread.cwd))).map(row => row.thread.id)),
    groups: new Map(both.map(row => [row.thread.id, row.group])) });
  // 다르게 묶으면 줄이 모두 새로 놓인다. 포인터가 들어온 때가 아니라 지금의 상태로 묶는다.
  const groupBy = (next: Grouping) => {
    setGrouping(next);
    if (frozen) freeze();
    try { localStorage.setItem(GROUPING, next); } catch { /* 이 창에서만 바뀐다. */ }
  };
  const recentRows: RecentRows = { hold: frozen !== null, isRenaming: (id) => Boolean(renames[id]) };
  const usual = useMemo(() => new Map(listed.map((folder) => [folder.cwd, usualBranch(folder.threads)])), [listed]);
  const renderThread = (row: AttentionThread, showFolder = true) => claudeRows.includes(row)
    ? <ClaudeThreadRow key={row.thread.id} row={row} mixed pins={claudePins} parents={parents} onOpenThread={onOpenRemoteThread} onReadSessionId={onReadSessionId} />
    : <ThreadRow key={row.thread.id} thread={row.thread} folder={row.thread.cwd} place={showFolder ? placeName(row.thread.cwd, parents) : null}
      secondLine={showFolder || (frozen ? frozen.tall.has(row.thread.id) : needsSecondLine(row, usual.get(row.thread.cwd)))} usual={usual.get(row.thread.cwd) ?? null} row={row} renaming={renames[row.thread.id] ?? false} onRenaming={setRenaming} pinned={pinned.has(row.thread.id)}
      onTogglePin={togglePin} actions={connection?.phase === "connected" ? threadActions : undefined}
      chosen={chosen.has(row.thread.id)} many={chosen.has(row.thread.id) && chosenRows.length > 1 ? chosenRows.length - chosenRunning : null} onChoose={() => choose(row.thread.id)}
      onArchive={() => void archive(chosen.has(row.thread.id) ? chosenRows : [row])} onOpenThread={onOpenThread} />;
  const view = useUiStore((state) => state.view);
  const akraOpened = useAkraOpened();
  const theme = useUiStore((state) => state.theme);
  const phase = connection?.phase ?? "connecting";
  const zoom = useZoomFactor("sidebar");
  // macOS 창 단추 밑의 끌기 칸은 위 막대의 높이를 따른다. 사이드바 배율로 나누어 두 배율이 달라도 단추가 항목과 겹치지 않는다.
  const dragScale = useZoomFactor("topbar") / zoom;

  return (
    <nav className="sidebar" style={zoomStyle(zoom)} data-zoom-scope="sidebar" data-testid="folders">
      <div className="sidebar-drag" style={dragScale === 1 ? undefined : ({ "--drag-scale": dragScale } as React.CSSProperties)} />
      <div className="sidebar-nav">
        <AkraEntry />
        <button type="button" className={!akraOpened && view === "home" ? "nav-item selected" : "nav-item"} onClick={() => openNewThread()} data-testid="new-folder-thread">
          <Icon name="pencil" />
          <span>{t("common.newThread")}</span>
          <kbd>{MOD_KEY}N</kbd>
        </button>
        <button type="button" className={!akraOpened && view === "fleet" ? "nav-item selected" : "nav-item"} onClick={() => showView("fleet")} data-testid="fleet-open">
          <Icon name="grid" />
          <span>{t("common.fleet")}</span>
          <FleetBadge />
        </button>
        <button type="button" className="nav-item" onClick={() => useUiStore.setState({ overlay: "palette" })}>
          <Icon name="search" />
          <span>{t("common.palette")}</span>
          <kbd>{MOD_KEY}K</kbd>
        </button>
      </div>
      <div className="sidebar-scroll" ref={list} {...(threadActions && phase === "connected" ? listProps : {})} onMouseLeave={() => setFrozen(null)} onMouseEnter={freeze}>
        {/* 원격 구역은 맨 위에 둔다. 로컬 스레드가 많으면 아래에 둔 구역은 스크롤해야 보여서 없는 것처럼 보인다. */}
        {accountHost && <DotsSection key={`dots:${accountHost}`} host={accountHost} onOpenThread={onOpenRemoteThread} />}
        {accountHost && <ChatsSection key={`chats:${accountHost}`} host={accountHost} onReload={onReloadChats} />}
        <ClaudeOffer />
        {sectionHosts.map((host) => <RemoteSection key={host} host={host} claudeList={host === CLAUDE_HOST ? { rows: claudeRows, pins: claudePins, parents, mixed } : undefined} onOpenThread={onOpenRemoteThread}
          onStartThread={writeHosts.includes(host) ? onStartRemoteThread : undefined} onLoadToolHosts={onLoadToolHosts} onReload={onReloadRemoteThreads} onReadSessionId={onReadSessionId} />)}
        {(mixed ? both : folders).length === 0 && <p className="empty-row">{t(claudeRows.length > 0 ? "sidebar.noCodex" : "sidebar.empty")}</p>}
        {both.length > 0 && <div className="segmented sidebar-group" role="group" aria-label={t("sidebar.groupBy")}>
          <button type="button" className={grouping === "project" ? "selected" : undefined}
            aria-pressed={grouping === "project"} onClick={() => groupBy("project")}>{t("common.project")}</button>
          <button type="button" className={grouping === "status" ? "selected" : undefined}
            aria-pressed={grouping === "status"} onClick={() => groupBy("status")}>{t("common.status")}</button>
        </div>}
        {pinnedRows.length > 0 && <section className="project" data-testid="pinned-threads">
          <header className="project-header"><span className="section-label">{t("common.pinned")}</span></header>
          <ul>{pinnedRows.map((row) => renderThread(row))}</ul>
        </section>}
        {grouping === "project" ? <RecentProjects sections={sections} recentRows={recentRows} rowsOf={section => rows.filter(row => section.members.includes(row.thread.cwd))}
          render={(section, own) => <FolderSection key={section.id} section={section} parent={parents.get(section.cwd)} connected={phase === "connected"} recentRows={recentRows} count={threadsShown(sections.length)}
            render={(row) => renderThread(row, false)} rows={own.filter(row => !pinned.has(row.thread.id))} />} />
          : ATTENTION_GROUPS.map(group => {
          const members = shownRows.filter(row => (frozen?.groups.get(row.thread.id) ?? row.group) === group.id && !isPinned(row));
          return members.length > 0 && <section key={group.id} className="project" data-attention-group={group.id}>
            <header className="project-header"><span className="section-label">{group.title}</span></header>
            <RecentThreads rows={members} count={THREADS_SHOWN} {...recentRows} render={(row) => renderThread(row)} />
          </section>;
        })}
        {phase === "connected" && threadActions && <ArchivedThreads actions={threadActions} listed={rows.length} onOpenThread={onOpenThread} />}
      </div>
      {/* 목록 밖에 둔다. 목록 안에 두면 줄이 밀리고, 아래로 내려 보관했을 때 보이지 않는다. */}
      {threadActions && phase === "connected" && (chosenRows.length > 0 ? (
        <div className="archived-notice" role="status" data-testid="chosen-threads" data-choice>
          <span>{t("sidebar.chosen", { count: chosenRows.length })}{chosenRunning > 0 ? ` · ${t("sidebar.chosenRunning", { count: chosenRunning })}` : chosenRows.length === 1 ? ` · ${t("sidebar.chooseMore", { keys: CHOOSE_KEYS })}` : ""}</span>
          <button type="button" className="button" disabled={moving > 0 || chosenRunning === chosenRows.length} onClick={() => void archive(chosenRows)} data-testid="chosen-archive">{t("sidebar.archiveCount", { count: chosenRows.length - chosenRunning })}</button>
          <button type="button" className="icon-button" title={t("sidebar.clearChoice")} onClick={clear}><Icon name="close" size={12} /></button>
        </div>
      ) : stillArchived.length > 0 && (
        <div className="archived-notice" role="status" data-testid="archived-notice">
          <span>{stillArchived.length === 1 ? t("sidebar.archived", { title: stillArchived[0]!.title }) : t("sidebar.archivedCount", { count: stillArchived.length })}</span>
          {/* 되돌리지 못한 것은 남겨 다시 누를 수 있게 한다. */}
          <button type="button" className="button" data-testid="archived-undo" disabled={moving > 0}
            // 그동안 다른 스레드를 보관했으면 그 알림을 남긴다.
            onClick={() => void move(stillArchived, threadActions.unarchive, (count) => count > 1 ? t("sidebar.unarchiveFailedCount", { count }) : t("sidebar.unarchiveFailed")).then((left) => setArchived((now) => (now === archived ? left : now)))}>{t("sidebar.unarchive")}</button>
          <button type="button" className="icon-button" title={t("common.close")} onClick={() => setArchived([])}><Icon name="close" size={12} /></button>
        </div>
      ))}
      <LowDiskLine />
      <AccountLimitsLine />
      <footer className="sidebar-footer">
        <button type="button" className="connection diagnostic-connection" title={[t("sidebar.diagnosticsHint"), codexVersion, versionNote].filter(Boolean).join("\n")} aria-label={t("sidebar.diagnostics")} data-testid="diagnostics-open" onClick={() => useUiStore.setState({ overlay: "diagnostics" })}>
          <span className={`connection-dot connection-${phase}`} />
          <span data-testid="connection-phase">{PHASE_LABEL[phase]}</span>
          {phase === "connected" && codexVersion && <span className="codex-version" data-testid="codex-version"> · {codexVersion}</span>}
          {phase === "disconnected" && connection?.retryInMs !== undefined && <span className="connection-retry"> · {t("sidebar.reconnectIn", { count: Math.round(connection.retryInMs / 1000) })}</span>}
        </button>
        <button type="button" className="icon-button" title={t("common.shortcuts")} onClick={() => useUiStore.setState({ overlay: "shortcuts" })}>
          <Icon name="keyboard" />
        </button>
        <button type="button" className="icon-button" title={t("sidebar.settings", { key: MOD_KEY })} onClick={() => openSettings()} data-testid="settings-open">
          <Icon name="sliders" />
        </button>
        <button type="button" className="icon-button" title={t("sidebar.theme")} onClick={toggleTheme}>
          <Icon name={theme === "dark" ? "sun" : "moon"} />
        </button>
      </footer>
    </nav>
  );
}
