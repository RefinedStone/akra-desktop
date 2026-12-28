// 대화 영역의 오른쪽 클릭 메뉴이다 (#2842). 선택한 글의 인용·복사, 메시지·코드 복사, 찾기, 여기서 갈래를 준다.
// 되감기는 넣지 않는다. 메뉴를 그리면 운영체제의 편집 메뉴는 이 영역에서 뜨지 않는다.
import { useEffect, useRef } from "react";

import { t } from "../../shared/i18n";
import { useMenuDismissal } from "../views/menuDismissal";
import { useFittedMenuPosition } from "../views/menuPosition";
import { copyText } from "./copyText";
import type { TaskDraftSource } from "../kernel/TaskEditor";

export interface ConversationMenuTarget {
  x: number;
  y: number;
  /** 대화 안에서 고른 글이다. 없으면 빈 글이다. */
  selection: string;
  taskSource?: TaskDraftSource | null;
  /** 누른 자리의 메시지에 있는 복사 단추이다. 원문(Markdown)을 복사한다. */
  messageCopy: HTMLButtonElement | null;
  /** 누른 자리의 질문에 있는 "고쳐서 갈래" 단추이다. */
  questionEdit?: HTMLButtonElement | null;
  /** 누른 자리의 끝난 턴이다. 진행 중인 턴은 나눌 수 없다. */
  turnId?: string | null;
  /** 누른 자리의 코드 블록이나 명령의 출력이다. */
  code: string | null;
  /** 누른 자리의 명령이다. 접힌 줄에서도 전체를 준다. */
  command?: string | null;
  /** 누른 자리의 링크 주소이다. 운영체제 메뉴의 링크 복사를 대신한다. */
  link: string | null;
  /** 누른 자리의 파일 링크가 가리키는 경로이다. */
  file?: string | null;
}

/** 메뉴를 열 자리의 정보를 모은다. 대화 밖이면 null 이다. */
export function conversationMenuTarget(event: { clientX: number; clientY: number; target: EventTarget | null }, container: Element): ConversationMenuTarget | null {
  const target = event.target instanceof Element ? event.target : null;
  if (!target || !container.contains(target)) return null;
  const selected = window.getSelection();
  const selection = selected && !selected.isCollapsed && selected.anchorNode && container.contains(selected.anchorNode) ? selected.toString() : "";
  const message = target.closest('.agent-message, [data-testid="item-user"]');
  const pre = target.closest("pre");
  return {
    x: event.clientX,
    y: event.clientY,
    selection,
    messageCopy: message?.querySelector<HTMLButtonElement>(".message-copy") ?? null,
    questionEdit: message?.querySelector<HTMLButtonElement>(".message-edit") ?? null,
    turnId: target.closest<HTMLElement>('[data-turn-id]:not([data-status="inProgress"])')?.dataset.turnId ?? null,
    // 명령의 글에는 앞의 "$ " 가 들어 있다. 명령은 따로 복사한다.
    code: pre && !pre.matches(".step-command, .approval-command") ? pre.textContent : null,
    command: target.closest<HTMLElement>("[data-command]")?.dataset.command ?? null,
    link: target.closest<HTMLAnchorElement>("a[href]:not([data-file])")?.href || null,
    file: target.closest<HTMLElement>("[data-file]")?.dataset.file ?? null,
  };
}

export function ConversationMenu({ target, onQuote, onCopyAll, onFind, onFork, onDraftTask, onClose }: {
  target: ConversationMenuTarget;
  onQuote?(text: string): void;
  onCopyAll(): void;
  onFind(): void;
  /** 고른 턴까지 나눈다. 턴이 없으면 마지막으로 끝난 턴까지이다. */
  onFork?(turnId: string | null): void;
  onDraftTask?(source: TaskDraftSource): void;
  onClose(): void;
}) {
  const menu = useRef<HTMLUListElement>(null);
  const position = useFittedMenuPosition(menu, target);
  useMenuDismissal(menu, onClose);
  useEffect(() => {
    const previous = document.activeElement;
    menu.current?.querySelector<HTMLButtonElement>("button")?.focus({ preventScroll: true });
    return () => {
      if (previous instanceof HTMLElement && previous.isConnected && document.activeElement === document.body) previous.focus({ preventScroll: true });
    };
  }, []);
  const item = (label: string, testId: string, action: () => void) => (
    <li key={testId}>
      <button type="button" role="menuitem" data-testid={testId} onClick={() => { onClose(); action(); }}>{label}</button>
    </li>
  );
  const { selection, messageCopy, questionEdit, turnId = null, code, command, link, file } = target;
  return (
    <ul ref={menu} className="conversation-menu" role="menu" onKeyDown={(event) => {
      if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
      const buttons = Array.from(menu.current?.querySelectorAll<HTMLButtonElement>("button") ?? []);
      if (!buttons.length) return;
      event.preventDefault();
      const current = buttons.indexOf(document.activeElement as HTMLButtonElement);
      const next = event.key === "Home" ? 0 : event.key === "End" ? buttons.length - 1
        : (current + (event.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length;
      buttons[next]?.focus({ preventScroll: true });
    }} aria-label={t("conversation.menu")} style={{ left: position.x, top: position.y }} data-testid="conversation-menu">
      {target.taskSource && onDraftTask && item(t("conversation.taskFromSelection"), "draft-task-from-selection", () => onDraftTask(target.taskSource!))}
      {selection && onQuote && item(t("conversation.quoteSelection"), "conversation-menu-quote", () => onQuote(selection))}
      {selection && item(t("conversation.copySelection"), "conversation-menu-copy-selection", () => copyText(selection, t("conversation.selectionCopied")))}
      {link && item(t("conversation.copyLink"), "conversation-menu-copy-link", () => copyText(link, t("conversation.linkCopied")))}
      {file && item(t("conversation.copyFilePath"), "conversation-menu-copy-file", () => copyText(file, t("conversation.filePathCopied")))}
      {messageCopy && item(t("conversation.copyMessage"), "conversation-menu-copy-message", () => messageCopy.click())}
      {command && item(t("conversation.copyCommand"), "conversation-menu-copy-command", () => copyText(command, t("conversation.commandCopied")))}
      {code !== null && item(command ? t("conversation.copyOutput") : t("conversation.copyCode"), "conversation-menu-copy-code", () => copyText(code, command ? t("conversation.outputCopied") : t("conversation.codeCopied")))}
      {item(t("conversation.copyAll"), "conversation-menu-copy-all", onCopyAll)}
      {item(t("conversation.findHere"), "conversation-menu-find", onFind)}
      {questionEdit && item(t("conversation.editAndFork"), "conversation-menu-edit", () => questionEdit.click())}
      {onFork && item(turnId ? t("conversation.forkHere") : t("app.fork"), "conversation-menu-fork", () => onFork(turnId))}
    </ul>
  );
}
