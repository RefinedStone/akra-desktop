// 대화 안의 모델이 보낸 UI 도구 호출에 이 창이 답한다 (plan 36 §5.2, §5.8, §5.9). 판단은 모두 바로 끝난다.
// 이 창이 그 대화를 보이고, 설정과 그 대화의 켜짐이 모두 참일 때만 다룬다.
import { create } from "zustand";
import type { UiCallAnswer, UiCallRequest } from "../../shared/agentUi";
import { parseAkraReference } from "../../shared/akraReference";
import type { PanelId } from "../extensions/panelDefinitions";
import { openAkraReference } from "../session/akraReferences";
import { useDesktopStore } from "../session/desktopStore";
import { useSettings } from "../session/settingsStore";
import { useUiStore } from "../session/uiStore";

export interface AgentUiState {
  /** UI 도구를 등록한 대화이다. 값이 false 이면 사용자가 그 대화에서 껐다. */
  threads: Record<string, boolean>;
  /** 모델이 가리킨 스레드이다. 창은 "AI 가 가리킴 · 열기" 칩을 보이고, 사람이 눌러야 연다. */
  pointer: { fromThread: string; threadId: string } | null;
  /** 모델이 연 패널이다. 사용자가 패널을 바꾸면 지운다. */
  openedPanel: PanelId | null;
}

export const useAgentUi = create<AgentUiState>(() => ({ threads: {}, pointer: null, openedPanel: null }));

useUiStore.subscribe((state) => {
  if (useAgentUi.getState().openedPanel !== null && state.panel !== useAgentUi.getState().openedPanel) useAgentUi.setState({ openedPanel: null });
});

export function markAgentUiThread(threadId: string): void {
  useAgentUi.setState((state) => ({ threads: { ...state.threads, [threadId]: true } }));
}

export function setAgentUiEnabled(threadId: string, enabled: boolean): void {
  useAgentUi.setState((state) => threadId in state.threads ? { threads: { ...state.threads, [threadId]: enabled } } : state);
}

/** 창 한 줄이다. 모델은 이 줄로 지금 보기와 옆 패널을 안다. 다른 화면 글은 내지 않는다. */
export function windowLine(): string {
  const { view, panel } = useUiStore.getState();
  return `window view=${view} thread=${useDesktopStore.getState().openThreadId ?? "none"} panel=${panel ?? "none"}`;
}

export function answerUiCall(request: UiCallRequest): UiCallAnswer {
  if (!useSettings.getState().agentUi || useAgentUi.getState().threads[request.threadId] === false) {
    return { status: "disabled", text: "The user turned off AI screen control for this conversation." };
  }
  if (useUiStore.getState().view !== "thread" || useDesktopStore.getState().openThreadId !== request.threadId) {
    return { status: "not_visible", text: "This window no longer shows the conversation." };
  }
  if (request.tool === "ui_snapshot") return { status: "done", text: windowLine() };
  const target = request.arguments.target;
  const reference = typeof target === "string" ? parseAkraReference(target) : null;
  if (!reference) return { status: "denied", text: "target is not a valid akra: reference." };
  if (reference.kind === "thread") {
    useAgentUi.setState({ pointer: { fromThread: request.threadId, threadId: reference.id } });
    return { status: "needs_user", text: "The user sees an open chip for that conversation and decides." };
  }
  if (!openAkraReference(reference)) return { status: "denied", text: "This window cannot open that panel." };
  useAgentUi.setState({ openedPanel: useUiStore.getState().panel });
  return { status: "done", text: windowLine() };
}
