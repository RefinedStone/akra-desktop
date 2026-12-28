import { flushSync } from "react-dom";
import type { DesktopAgentAction, DesktopAgentAnswer, DesktopAgentProposal, DesktopAgentTheme } from "../../shared/desktopAgent";
import { t } from "../../shared/i18n";
import { threadDraftKey } from "../conversation/threadDraftKey";
import { openThreadCwd, useDesktopStore } from "../session/desktopStore";
import { HOME_DRAFT, isNarrowWindow, openPanel, setTheme, useUiStore } from "../session/uiStore";
import { hasUnsavedEdits } from "../session/unsavedEdits";
import { navigateDesktopReview } from "./desktopAgentReview";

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

interface PreparedAction {
  current: string;
  requested: string;
  apply(): boolean;
}

export function createDesktopAgentHandler(openThread: (threadId: string) => void) {
  let prepared: { id: string; expiresAt: number; action: PreparedAction } | undefined;
  return (action: DesktopAgentAction): DesktopAgentAnswer => {
    if (action.method === "action/apply") {
      const current = prepared;
      prepared = undefined;
      const denied = screenGuard(action);
      if (denied) return denied;
      if (!current || current.id !== action.preparationId) return { status: "stale" };
      if (Date.now() >= current.expiresAt) return { status: "timeout" };
      return { status: current.action.apply() ? "applied" : "stale" };
    }

    const denied = screenGuard(action);
    if (denied) return denied;
    if (action.method === "theme/read") return { status: "theme", theme: useUiStore.getState().theme };
    if (action.method === "review/read" || action.method === "review/navigate") {
      const state = useDesktopStore.getState();
      if (!state.openThreadId || state.transcript?.threadId !== state.openThreadId) return { status: "stale" };
      if (!visible('[data-testid="right-panel"][data-panel="review"] [data-testid="working-tree"]')) return { status: "needs_user" };
      if (action.method === "review/read" && visible('[data-testid="working-tree-empty"]')) return { status: "review", items: [] };
      return navigateDesktopReview(action);
    }
    if (action.method === "action/prepare") {
      if (Date.now() >= action.expiresAt) return { status: "timeout" };
      const proposal = prepareAction(action.proposal, openThread);
      if (!proposal) return { status: "stale" };
      prepared = { id: action.preparationId, expiresAt: action.expiresAt, action: proposal };
      return { status: "prepared", current: proposal.current, requested: proposal.requested };
    }
    return answerScreenAction(action.method);
  };
}

function screenGuard(action: DesktopAgentAction): DesktopAgentAnswer | undefined {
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
    visible('[data-testid="attachment-remove"], [contenteditable="true"]:focus, [data-testid="working-tree"] input:focus')) {
    return { status: "user_editing" };
  }
}

function answerScreenAction(method: "screen/read" | "panel/open"): DesktopAgentAnswer {
  const state = useDesktopStore.getState();
  const ui = useUiStore.getState();
  const { view } = ui;
  if (view === "remote") return { status: "stale" };
  const reviewAvailable = view === "thread" && !isNarrowWindowWithDock() && Boolean(
    state.openThreadId && state.transcript?.threadId === state.openThreadId && state.transcript.cwd,
  );
  if (method === "panel/open") {
    if (!reviewAvailable) return { status: "needs_user" };
    if (!visible('[data-testid="right-panel"][data-panel="review"] [data-testid="working-tree"]')) {
      if (ui.panel === "review") return { status: "needs_user" };
      flushSync(() => openPanel("review", "local"));
    }
  }
  const reviewOpen = visible('[data-testid="right-panel"][data-panel="review"] [data-testid="working-tree"]');
  if (method === "panel/open" && !reviewOpen) return { status: "needs_user" };
  return { status: "done", view, reviewAvailable, reviewOpen };
}

function prepareAction(proposal: DesktopAgentProposal, openThread: (threadId: string) => void): PreparedAction | undefined {
  const { theme, themeRevision, navigationRevision, view } = useUiStore.getState();
  if (proposal.kind === "theme") {
    return {
      current: themeLabel(theme),
      requested: themeLabel(proposal.theme),
      apply: () => {
        const latest = useUiStore.getState();
        if (latest.themeRevision !== themeRevision || latest.theme !== theme) return false;
        flushSync(() => setTheme(proposal.theme));
        return useUiStore.getState().theme === proposal.theme;
      },
    };
  }
  const target = localThread(proposal.threadId);
  if (!target) return undefined;
  const activeId = view === "thread" ? useDesktopStore.getState().openThreadId : null;
  const active = activeId ? localThread(activeId) : undefined;
  return {
    current: active?.label ?? t("agentUi.noLocalThread"),
    requested: target.label,
    apply: () => {
      if (useUiStore.getState().navigationRevision !== navigationRevision ||
        localThread(proposal.threadId)?.version !== target.version) return false;
      openThread(proposal.threadId);
      return true;
    },
  };
}

function localThread(id: string): { label: string; version: string } | undefined {
  for (const folder of useDesktopStore.getState().folders) {
    const thread = folder.threads.find((item) => item.id === id && !item.agentThread && !item.execution);
    if (thread) {
      const label = thread.title.replace(/[\p{C}\s]+/gu, " ").trim().slice(0, 120) || id;
      return { label, version: JSON.stringify([folder.cwd, thread.updatedAt, thread.title]) };
    }
  }
}

function themeLabel(theme: DesktopAgentTheme): string {
  return theme === "light" ? t("agentUi.lightTheme") : t("agentUi.darkTheme");
}

function isNarrowWindowWithDock(): boolean {
  const ui = useUiStore.getState();
  return isNarrowWindow() && (ui.dotDock !== null || ui.chatDock !== null);
}
