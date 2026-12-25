// 고른 글을 화면에 있는 대화의 초안 뒤에 붙인다 (#2842). 보내지 않는다.
import { CLAUDE_HOST } from "../session/desktopSession";
import { remoteHostStore, useDesktopStore } from "../session/desktopStore";
import { showsClaude } from "../session/localConversation";
import { setDraft, useUiStore } from "../session/uiStore";
import { remoteComposerKey } from "./composerAction";
import { threadDraftKey } from "./threadDraftKey";

/** 붙인 뒤에 입력창으로 간다. 열린 대화가 없으면 아무것도 하지 않는다. */
export function addToDraft(append: (draft: string, text: string) => string, text: string): void {
  const claude = showsClaude(useUiStore.getState()) ? remoteHostStore(CLAUDE_HOST).getState() : null;
  const threadId = (claude ?? useDesktopStore.getState()).openThreadId;
  if (!threadId) return;
  const key = claude ? remoteComposerKey(claude.connection?.endpoint ?? "", CLAUDE_HOST, threadId) : threadDraftKey(threadId);
  setDraft(key, append(useUiStore.getState().drafts[key] ?? "", text));
  requestAnimationFrame(() => document.querySelector<HTMLTextAreaElement>('[data-testid="composer-input"]')?.focus());
}
