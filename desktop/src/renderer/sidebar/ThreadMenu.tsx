// 사이드바 스레드의 오른쪽 클릭 메뉴와 이름 바꾸기 칸이다 (#2841). 로컬 스레드에만 쓴다. 원격·dot 스레드는 읽기 전용이다.
import { type FormEvent, useEffect, useRef, useState } from "react";

import type { WorkspaceFolder, WorkspaceThread } from "../session/desktopStore";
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
  /** 보관한 스레드의 한 쪽이다. 처음은 `null` 로 읽는다. */
  listArchived(cursor: string | null): Promise<{ folders: WorkspaceFolder[]; nextCursor: string | null }>;
  openFolder(path: string): Promise<boolean>;
}

export interface ThreadMenuProps {
  thread: WorkspaceThread;
  readonly candidate: string | undefined;
  folder: string;
  running: boolean;
  /** 여러 스레드를 고른 채로 열면 그 가운데 보관할 수 있는 수이다. 그때는 모두에게 하는 일만 보인다. */
  many: number | null;
  onChoose(): void;
  canSuggestTitle: boolean;
  pinned?: boolean;
  onTogglePin?(): void;
  onMarkUnread(): void;
  position: { x: number; y: number };
  onRename(): void;
  onSuggestTitle(): void;
  onArchive(): void;
  onOpenFolder(): void;
  onClose(): void;
}

function copy(text: string): void {
  void navigator.clipboard.writeText(text).catch(() => undefined);
}

export function ThreadMenu({ thread, candidate, folder, running, many, onChoose, canSuggestTitle, position, pinned, onTogglePin, onMarkUnread, onRename, onSuggestTitle, onArchive, onOpenFolder, onClose }: ThreadMenuProps) {
  const menu = useRef<HTMLUListElement>(null);
  const fitted = useFittedMenuPosition(menu, position);
  useEffect(() => {
    menu.current?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
    const close = (event: Event) => {
      if (event instanceof KeyboardEvent ? event.key !== "Escape" : menu.current?.contains(event.target as Node)) return;
      // 이 Esc 는 메뉴만 닫는다. 뒤에 열린 찾기 막대는 다음 Esc 가 닫는다.
      if (event instanceof KeyboardEvent) event.stopPropagation();
      onClose();
    };
    window.addEventListener("pointerdown", close, true);
    window.addEventListener("keydown", close, true);
    window.addEventListener("blur", onClose);
    return () => {
      window.removeEventListener("pointerdown", close, true);
      window.removeEventListener("keydown", close, true);
      window.removeEventListener("blur", onClose);
    };
  }, [onClose]);
  const item = (label: string, action: () => void, options: { disabled?: boolean; title?: string; testId?: string } = {}) => (
    <li>
      <button type="button" role="menuitem" disabled={options.disabled} title={options.title} data-testid={options.testId}
        onClick={() => { onClose(); action(); }}>{label}</button>
    </li>
  );
  const archive = item(many === null ? "보관" : `고른 스레드 ${many}개 보관`, onArchive, (many === null ? running : many === 0)
    ? { disabled: true, title: "진행 중인 턴이 있어 보관할 수 없습니다. 턴이 끝난 뒤에 하십시오.", testId: "thread-menu-archive" }
    : { testId: "thread-menu-archive" });
  if (many !== null) return (
    <ul ref={menu} className="thread-menu" role="menu" aria-label="고른 스레드 메뉴" style={{ left: fitted.x, top: fitted.y }} data-testid="thread-menu">{archive}</ul>
  );
  return (
    <ul ref={menu} className="thread-menu" role="menu" aria-label="스레드 메뉴" style={{ left: fitted.x, top: fitted.y }} data-testid="thread-menu">
      {onTogglePin && item(pinned ? "고정 해제" : "고정", onTogglePin, { testId: "thread-menu-pin" })}
      {item("읽지 않음으로 표시", onMarkUnread, { testId: "thread-menu-unread" })}
      {item(candidate === undefined ? "이름 바꾸기" : "제목 후보 검토 및 저장…", onRename, { testId: "thread-menu-rename" })}
      {item("AI 로 제목 다시 만들기…", onSuggestTitle, canSuggestTitle
        ? { testId: "thread-menu-suggest-title" }
        : { disabled: true, title: "이 창에서 보낸 마지막 턴이 끝난 뒤에 한 번 쓸 수 있습니다.", testId: "thread-menu-suggest-title" })}
      {archive}
      {item("여러 개 고르기", onChoose, { testId: "thread-menu-choose" })}
      {item("폴더 열기", onOpenFolder, { testId: "thread-menu-open-folder" })}
      {item("경로 복사", () => copy(folder), { testId: "thread-menu-copy-path" })}
      {thread.branch && item("브랜치 복사", () => copy(thread.branch!), { testId: "thread-menu-copy-branch" })}
      {item("ID 복사", () => copy(thread.id), { testId: "thread-menu-copy-id" })}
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
      <input autoFocus aria-label="스레드 이름" value={value} maxLength={200} data-testid="thread-rename-input"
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
