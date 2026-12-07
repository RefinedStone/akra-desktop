// 대화 안의 모델이 보낸 UI 도구 호출에 이 창이 답한다 (plan 36 §5.2, §5.8, §5.9). 판단은 모두 바로 끝난다.
// 대화별 끄기는 main 이 가지고 거절한다. 이 창은 설정과 "이 창이 그 대화를 보이는가"만 본다.
import { create } from "zustand";
import type { UiCallAnswer, UiCallRequest } from "../../shared/agentUi";
import { parseAkraReference, type AkraReference } from "../../shared/akraReference";
import type { PanelId } from "../extensions/panelDefinitions";
import { openAkraReference, referencePanel } from "../session/akraReferences";
import { useDesktopStore } from "../session/desktopStore";
import { useSettings } from "../session/settingsStore";
import { hasUnsavedEdits } from "../session/unsavedEdits";
import { useUiStore } from "../session/uiStore";
import { readFieldValue, snapshotLines } from "./collector";
import { fillField } from "./fill";
import { answerWait, asAgent } from "./screenEvents";
import { invokeAction } from "./invoke";

export interface AgentUiState {
  /**
   * 모델이 가리켰지만 창이 열지 않은 위치이다: 스레드, 또는 저장하지 않은 편집을 버리게 되는 패널. 창은
   * "AI 가 가리킴 · 열기" 칩을 보이고, 사람이 눌러야 연다.
   */
  pointer: { fromThread: string; reference: AkraReference; held?: "editing" | "dialog" } | null;
  /** 모델이 연 패널이다. 사용자가 패널을 바꾸면 지운다. */
  openedPanel: PanelId | null;
}

export const useAgentUi = create<AgentUiState>(() => ({ pointer: null, openedPanel: null }));

useUiStore.subscribe((state) => {
  const opened = useAgentUi.getState().openedPanel;
  if (opened !== null && state.panel !== opened) useAgentUi.setState({ openedPanel: null });
});

/** 창 한 줄이다. 모델은 이 줄로 지금 보기와 옆 패널을 안다. 다른 화면 글은 내지 않는다. */
export function windowLine(): string {
  const { view, panel } = useUiStore.getState();
  return `window view=${view} thread=${useDesktopStore.getState().openThreadId ?? "none"} panel=${panel ?? "none"}`;
}

/**
 * `field` 가 있으면 그 칸의 값을 `offset` 부터 읽는다. surface snapshot 이 자른 긴 값의 나머지를 이렇게 읽는다. 0 이 아닌
 * offset 은 잘림 표시의 `revision` 이 있어야 한다. 그 사이 값이나 편집 대상이 바뀌면 `stale` 이다.
 */
function snapshot({ surface, field, offset, revision }: UiCallRequest["arguments"]): UiCallAnswer {
  if (field === undefined) return { status: "done", text: [windowLine(), ...snapshotLines(surface)].join("\n") };
  const start = typeof offset === "number" ? offset : 0;
  if (start > 0 && typeof revision !== "string") {
    return { status: "denied", text: "Reading from an offset needs the revision from the cut marker or the previous chunk." };
  }
  const read = typeof surface === "string" && typeof field === "string"
    ? readFieldValue(`${surface}/${field}`, start, typeof revision === "string" ? revision : undefined)
    : null;
  if (!read) return { status: "denied", text: "field needs surface and must name a field whose value the window shows." };
  if (read.status === "stale") {
    return { status: "stale", text: `The value changed (revision now ${read.revision}). Read it again from offset 0.` };
  }
  return { status: "done", text: [windowLine(), ...read.lines].join("\n") };
}

export function answerUiCall(request: UiCallRequest, now = Date.now()): UiCallAnswer | Promise<UiCallAnswer> {
  // main 은 기한이 지나면 실패를 이미 답했다. 늦게 받은 호출로 화면을 바꾸지 않는다.
  if (request.deadline !== undefined && now > request.deadline) return { status: "not_visible", text: "The call expired before the window could act." };
  if (!useSettings.getState().agentUi) return { status: "disabled", text: "AI screen control is turned off in the settings." };
  if (useUiStore.getState().view !== "thread" || useDesktopStore.getState().openThreadId !== request.threadId) {
    return { status: "not_visible", text: "This window no longer shows the conversation." };
  }
  if (request.tool === "ui_snapshot") return snapshot(request.arguments);
  // 채우기도 위의 기한 검사를 지난 뒤에만 화면을 바꾼다.
  if (request.tool === "ui_fill") return fillField(request.arguments, undefined, now);
  if (request.tool === "ui_invoke") return invokeAction(request.arguments);
  if (request.tool === "ui_wait") return answerWait(request.arguments).then((answer) => {
    // The window or settings can change while the asynchronous wait is pending.
    if (!useSettings.getState().agentUi) return { status: "disabled", text: "AI screen control is turned off in the settings." };
    if (useUiStore.getState().view !== "thread" || useDesktopStore.getState().openThreadId !== request.threadId) {
      return { status: "not_visible", text: "This window no longer shows the conversation." };
    }
    return answer;
  });
  // `ui_ask` 와 `ui_present` 는 main 이 바로 답한다. 카드는 대화 기록에서 그린다 (plan 36 §5.7).
  if (request.tool !== "ui_open") return { status: "denied", text: "This window does not answer that tool." };
  // 모델이 연 패널의 사건은 actor 가 agent 이다 (AU7).
  return asAgent(() => openTarget(request));
}

function openTarget(request: UiCallRequest): UiCallAnswer {
  const target = request.arguments.target;
  const reference = typeof target === "string" ? parseAkraReference(target) : null;
  if (!reference) return { status: "denied", text: "target is not a valid akra: reference." };
  // 패널을 바꾸거나 대화 상자를 닫으면 사용자의 저장하지 않은 값이 사라진다 (plan 36 §4.2). 사람이 정한다.
  const { panel, overlay } = useUiStore.getState();
  const opens = referencePanel(reference);
  if (opens !== null && (overlay !== null || (opens !== panel && hasUnsavedEdits()))) {
    useAgentUi.setState({ pointer: { fromThread: request.threadId, reference, held: overlay !== null ? "dialog" : "editing" } });
    return { status: "needs_user", text: "The user is editing in this window. The user sees an open chip and decides." };
  }
  // 여는 규칙은 답변의 버튼과 같다 (#3177). 열지 않은 참조는 사람이 정한다. 모르는 패널만 거절한다.
  // 출처 `agent` 는 패널이 이 위치를 고를 때 화면 사건(AU7)의 actor 가 된다.
  if (!openAkraReference(reference, "agent")) {
    if (reference.kind === "panel") return { status: "denied", text: "This window has no such panel." };
    if (reference.kind === "thread") useAgentUi.setState({ pointer: { fromThread: request.threadId, reference } });
    return { status: "needs_user", text: "The user sees an open chip for that conversation and decides." };
  }
  useAgentUi.setState({ openedPanel: useUiStore.getState().panel });
  // 패널 안의 위치는 패널이 준비되면 가져간다. 그 위치가 패널에 없으면 패널이 사용자에게 알린다.
  return { status: "done", text: reference.kind === "panel" ? windowLine() : `${windowLine()} position=requested` };
}
