import { flushSync } from "react-dom";
import type { DesktopAgentAction, DesktopAgentAnswer } from "../../shared/desktopAgent";
import { threadDraftKey } from "../conversation/threadDraftKey";
import { openThreadCwd, useDesktopStore } from "../session/desktopStore";
import { HOME_DRAFT, isNarrowWindow, openPanel, useUiStore } from "../session/uiStore";
import { hasUnsavedEdits } from "../session/unsavedEdits";

export function desktopAgentScope(): string | null {
  const state = useDesktopStore.getState();
  const ui = useUiStore.getState();
  return state.connection?.phase === "connected" && ui.view !== "remote"
    ? JSON.stringify([ui.view, ui.homeCwd, state.kernel.workspace, state.openThreadId, openThreadCwd(state)])
    : null;
}

function visible(selector: string): boolean {
  return Array.from(document.querySelectorAll<HTMLElement>(selector))
    .some((element) => element.checkVisibility({ visibilityProperty: true }));
}

export function answerDesktopAgentAction(action: DesktopAgentAction): DesktopAgentAnswer {
  if (Date.now() >= action.deadline) return { status: "timeout" };
  if (document.visibilityState !== "visible" || desktopAgentScope() !== action.scope) return { status: "stale" };
  const state = useDesktopStore.getState();
  const ui = useUiStore.getState();
  const { view } = ui;
  if (view === "remote") return { status: "stale" };
  if (ui.overlay !== null || state.pendingApprovals.some((approval) => approval.threadId === state.openThreadId) ||
    visible('dialog[open], [role="dialog"], [role="alertdialog"], [data-testid="branch-pr-form"]')) {
    return { status: "needs_user" };
  }
  if (hasUnsavedEdits()) return { status: "user_editing" };
  const draftKey = view === "home" ? HOME_DRAFT
    : view === "thread" && state.openThreadId ? threadDraftKey(state.openThreadId) : null;
  if ((draftKey && (ui.drafts[draftKey]?.trim() || ui.fileLists[draftKey]?.some((item) => item.included))) ||
    visible('[data-testid="attachment-remove"], [contenteditable="true"]:focus')) {
    return { status: "user_editing" };
  }
  const reviewAvailable = view === "thread" && !isNarrowWindowWithDock() && Boolean(
    state.openThreadId && state.transcript?.threadId === state.openThreadId && state.transcript.cwd,
  );
  if (action.method === "panel/open") {
    if (!reviewAvailable) return { status: "needs_user" };
    if (!visible('[data-testid="right-panel"][data-panel="review"] [data-testid="working-tree"]')) {
      if (ui.panel === "review") return { status: "needs_user" };
      flushSync(() => openPanel("review", "local"));
    }
  }
  const reviewOpen = visible('[data-testid="right-panel"][data-panel="review"] [data-testid="working-tree"]');
  if (action.method === "panel/open" && !reviewOpen) return { status: "needs_user" };
  return { status: "done", view, reviewAvailable, reviewOpen };
}

function isNarrowWindowWithDock(): boolean {
  const ui = useUiStore.getState();
  return isNarrowWindow() && (ui.dotDock !== null || ui.chatDock !== null);
}
