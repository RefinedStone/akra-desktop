// 사이드바 스레드의 오른쪽 클릭 메뉴와 이름 바꾸기 칸이다 (#2841). 로컬 스레드와 Claude 대화에 쓴다. 다른 원격·dot 스레드는 읽기 전용이다.
import { type FormEvent, useEffect, useRef, useState } from "react";

import { t } from "../../shared/i18n";
import { copyText } from "../conversation/copyText";
import { openInCodexApp, useCodexApp } from "../session/codexApp";
import type { WorkspaceFolder, WorkspaceThread } from "../session/desktopStore";
import { useMenuDismissal } from "../views/menuDismissal";
import { useFittedMenuPosition } from "../views/menuPosition";

/** 스레드에 대한 요청이다. App 이 열린 세션으로 보낸다. */
export interface ThreadActions {
  candidate(threadId: string): string | undefined;
  /** #3391: AI title candidate from the latest completed turn this window sent. Does not rename. */
  canSuggestTitle(threadId: string): boolean;
  suggestTitle(threadId: string): Promise<string | null>;
  rename(threadId: string, name: string): Promise<void>;
  archive(threadId: string): Promise<void>;
  unarchive(threadId: string): Promise<void>;
  /** 보관한 대화를 지운다. 되돌릴 수 없으므로 부르기 전에 묻는다. */
  remove(threadId: string): Promise<void>;
  pin(threadId: string, pinned: boolean): Promise<void>;
  markUnread(threadId: string): void;
  /** 보관한 스레드의 한 쪽이다. 처음은 `null` 로 읽는다. */
  listArchived(cursor: string | null): Promise<{ folders: WorkspaceFolder[]; nextCursor: string | null }>;
}

export interface ThreadMenuProps {
  thread: WorkspaceThread;
  folder: string;
  pinned?: boolean;
  onTogglePin?(): void;
  onMarkUnread(): void;
  position: { x: number; y: number };
  /** Codex 대화에만 있는 일이다. Akra 의 Claude host 에는 이름과 보관을 바꾸는 요청이 없다. */
  codex?: {
    readonly candidate: string | undefined;
    running: boolean;
    /** 여러 스레드를 고른 채로 열면 그 가운데 보관할 수 있는 수이다. 그때는 모두에게 하는 일만 보인다. */
    many: number | null;
    onChoose(): void;
    canSuggestTitle: boolean;
    onRename(): void;
    onSuggestTitle(): void;
    onArchive(): void;
  };
  onOpenFolder(): void;
  /** 복사할 id 가 스레드의 id 가 아닐 때만 있다. */
  onCopyId?(): void;
  onClose(): void;
}

export function ThreadMenu({ thread, folder, position, pinned, onTogglePin, onMarkUnread, codex, onOpenFolder, onCopyId, onClose }: ThreadMenuProps) {
  const menu = useRef<HTMLUListElement>(null);
  const codexApp = useCodexApp((state) => state.knows);
  const fitted = useFittedMenuPosition(menu, position);
  useMenuDismissal(menu, onClose);
  useEffect(() => { menu.current?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus(); }, []);
  const item = (label: string, action: () => void, options: { disabled?: boolean; title?: string; testId?: string } = {}) => (
    <li>
      <button type="button" role="menuitem" disabled={options.disabled} title={options.title} data-testid={options.testId}
        onClick={() => { onClose(); action(); }}>{label}</button>
    </li>
  );
  const archive = codex && item(codex.many === null ? t("common.archive") : t("sidebar.archiveChosen", { count: codex.many }), codex.onArchive, (codex.many === null ? codex.running : codex.many === 0)
    ? { disabled: true, title: t("sidebar.archiveBlocked"), testId: "thread-menu-archive" }
    : { testId: "thread-menu-archive" });
  if (codex && codex.many !== null) return (
    <ul ref={menu} className="thread-menu" role="menu" aria-label={t("sidebar.chosenMenu")} style={{ left: fitted.x, top: fitted.y }} data-testid="thread-menu">{archive}</ul>
  );
  return (
    <ul ref={menu} className="thread-menu" role="menu" aria-label={t("sidebar.threadMenu")} style={{ left: fitted.x, top: fitted.y }} data-testid="thread-menu">
      {onTogglePin && item(pinned ? t("common.unpin") : t("common.pin"), onTogglePin, { testId: "thread-menu-pin" })}
      {item(t("sidebar.markUnread"), onMarkUnread, { testId: "thread-menu-unread" })}
      {codex && <>
        {item(codex.candidate === undefined ? t("common.rename") : t("sidebar.titleReview"), codex.onRename, { testId: "thread-menu-rename" })}
        {item(t("sidebar.titleSuggest"), codex.onSuggestTitle, codex.canSuggestTitle
          ? { testId: "thread-menu-suggest-title" }
          : { disabled: true, title: t("sidebar.titleSuggestHint"), testId: "thread-menu-suggest-title" })}
        {archive}
        {item(t("sidebar.chooseMany"), codex.onChoose, { testId: "thread-menu-choose" })}
        {codexApp && item(t("sidebar.openInCodex"), () => void openInCodexApp(thread.id), { testId: "thread-menu-codex-app" })}
      </>}
      {item(t("common.openFolder"), onOpenFolder, { testId: "thread-menu-open-folder" })}
      {item(t("common.copyPath"), () => copyText(folder, t("sidebar.pathCopied")), { testId: "thread-menu-copy-path" })}
      {thread.branch && item(t("sidebar.copyBranch"), () => copyText(thread.branch!, t("sidebar.branchCopied")), { testId: "thread-menu-copy-branch" })}
      {item(t("sidebar.copyId"), onCopyId ?? (() => copyText(thread.id, t("sidebar.idCopied"))), { testId: "thread-menu-copy-id" })}
    </ul>
  );
}

/** 이름 바꾸기 칸이다. Enter 로 보내고 Escape 나 포커스를 잃으면 취소한다. */
export function ThreadRenameInput({ title, candidate, suggested, onSubmit, onCancel }: {
  readonly title: string;
  readonly candidate: string | undefined;
  /** An AI suggestion the person asked for. It is only the starting text; saving is still the person's. */
  readonly suggested?: string;
  onSubmit(name: string, candidate: string | undefined): void;
  onCancel(): void;
}) {
  const [initial] = useState({ title, candidate });
  const [value, setValue] = useState(suggested ?? candidate ?? title);
  const current = title === initial.title && candidate === initial.candidate;
  useEffect(() => { if (!current) onCancel(); }, [current, onCancel]);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (current && value.trim() && (candidate !== undefined || value.trim() !== title)) onSubmit(value, initial.candidate);
    else onCancel();
  };
  return (
    <form className="thread-rename" onSubmit={submit}>
      <input autoFocus aria-label={t("sidebar.threadName")} value={value} maxLength={200} data-testid="thread-rename-input"
        onChange={(event) => setValue(event.target.value)} onBlur={onCancel}
        onKeyDown={(event) => {
          if (event.key === "Enter" && (event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229)) event.preventDefault();
          if (event.key !== "Escape") return;
          event.stopPropagation();
          onCancel();
        }} onFocus={(event) => event.target.select()} />
    </form>
  );
}
