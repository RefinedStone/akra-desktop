// 대화 안의 모델이 허용한 버튼을 누른다 (plan 36 §5.5). `local` 버튼은 창 안에서 끝나므로 바로 누른다. `commit` 버튼은
// 요청을 보내거나 설정을 적용하거나 다른 칸의 값을 버리므로 누르지 않는다. 버튼을 "준비됨"으로 표시하고 사람이 누른다.
// 준비된 surface 의 칸은 모델이 채우지 못한다(`armed`). 그래서 사용자가 읽은 값과 보내는 값이 같다. 그 surface 의 칸이
// 바뀌거나, 편집 대상이 바뀌거나, 사용자가 버튼을 누르면 준비가 풀린다.
import { create } from "zustand";
import type { UiCallAnswer } from "../../shared/agentUi";
import { collectAgentElements, findAgentElement, surfacesOf, valueRevision } from "./collector";
import { isAgentFilling, isSurfaceComposing, setArmedCheck, useAgentFills } from "./fill";
import { asAgent } from "./screenEvents";

/** 준비된 버튼이다. `fields` 는 준비한 때 그 surface 의 칸 값과 편집 대상의 지문이다. */
export interface ArmedAction {
  readonly action: string;
  readonly fields: string;
}

/** surface 마다 준비된 버튼 하나이다. 같은 surface 에서 다시 준비하면 앞의 것을 바꾼다. */
export const useArmedActions = create<Readonly<Record<string, ArmedAction>>>(() => ({}));

/** 모델의 누르기가 사건을 보내는 중이다. 아래의 사용자 처리기는 이 누름을 사용자의 것으로 보지 않는다. */
let invoking = false;

const surfaceName = (name: string): string => name.slice(0, name.indexOf("/"));

/**
 * surface 의 칸 값(checkbox 상태 포함)과 편집 대상의 지문이다. 안쪽 surface 의 칸도 넣는다(`surfacesOf`). 코드가 값을
 * 바꾸거나 다른 대상을 열면 달라진다.
 */
function fieldsPrint(surface: string, root?: ParentNode): string {
  return collectAgentElements(root).filter((element) => element.kind === "field" && surfacesOf(element.element).includes(surface))
    .map((element) => `${element.name}=${valueRevision(element)}:${element.checked}`).join("\n");
}

export function disarm(surface: string): void {
  if (!(surface in useArmedActions.getState())) return;
  useArmedActions.setState((armed) => Object.fromEntries(Object.entries(armed).filter(([key]) => key !== surface)), true);
}

/** 준비가 아직 유효한가: 버튼이 그대로 있고 surface 의 칸과 편집 대상이 준비한 때와 같다. 아니면 준비를 푼다. */
export function checkArmed(surface: string, root?: ParentNode): boolean {
  const armed = useArmedActions.getState()[surface];
  if (!armed) return false;
  const button = findAgentElement(armed.action, root);
  if (button && !button.disabled && !isSurfaceComposing(surface) && fieldsPrint(surface, root) === armed.fields) return true;
  disarm(surface);
  return false;
}

setArmedCheck((surface) => checkArmed(surface));

// 사건이 끝난 뒤에 푼다. 캡처 단계에서 바로 풀면 React 가 onChange·submit 전에 다시 그려 입력과 누름을 잃는다.
const after = (run: () => void): void => { setTimeout(run, 0); };

/** 사용자의 입력이 준비된 surface 안에서 일어나면 준비를 푼다. 모델의 채우기는 `armed` 로 이미 막혀 있다. */
export function handleUserChange(event: Pick<Event, "target">, settle: (run: () => void) => void = after): void {
  if (isAgentFilling() || invoking) return;
  for (const surface of surfacesOf(event.target as Element | null)) {
    if (surface in useArmedActions.getState()) settle(() => disarm(surface));
  }
}

/** 사용자가 준비된 버튼을 누르면 보통의 누름으로 실행되고 준비는 끝난다. */
export function handleUserClick(event: Pick<Event, "target">, root?: ParentNode, settle: (run: () => void) => void = after): void {
  if (invoking) return;
  const target = event.target as Element | null;
  for (const [surface, armed] of Object.entries(useArmedActions.getState())) {
    const button = findAgentElement(armed.action, root);
    if (button && target && button.element.contains(target)) settle(() => disarm(surface));
  }
}

globalThis.document?.addEventListener("compositionstart", handleUserChange, true);
globalThis.document?.addEventListener("input", handleUserChange, true);
globalThis.document?.addEventListener("change", handleUserChange, true);
globalThis.document?.addEventListener("click", handleUserClick, true);

const denied = (text: string): UiCallAnswer => ({ status: "denied", text });

/** 그 surface 에서 모델이 채운 칸의 수이다. "준비됨" 표시가 보인다. */
export const filledCount = (surface: string, marks: Readonly<Record<string, unknown>>): number =>
  Object.keys(marks).filter((name) => name.startsWith(`${surface}/`)).length;

/** `ui_invoke {action}` 이다. `local` 은 바로 누르고, `commit` 은 준비만 한다. 판단은 바로 끝난다. */
export function invokeAction(args: Readonly<Record<string, unknown>>, root?: ParentNode): UiCallAnswer {
  const { action } = args;
  if (typeof action !== "string") return denied("action must be a button name from ui_snapshot.");
  const target = findAgentElement(action, root);
  if (!target || target.kind !== "action") return denied(`No allowed button is named ${action}.`);
  if (target.disabled) return denied("The button is disabled.");
  if (isSurfaceComposing(target.surface)) {
    disarm(target.surface);
    return { status: "user_editing", text: "The user is composing text on this surface. Read it again later." };
  }
  if (target.actionClass === "local") {
    // 화면 사건(AU7)은 이 누름의 action_invoked 를 actor agent 로 적는다. 사람이 누른 준비된 버튼은 user 이다.
    asAgent(() => {
      invoking = true;
      try {
        (target.element as HTMLElement).click();
      } finally {
        invoking = false;
      }
    });
    return { status: "done", text: `action ${action} ran in the window. Nothing was sent.` };
  }
  useArmedActions.setState({ [target.surface]: { action, fields: fieldsPrint(target.surface, root) } });
  const filled = filledCount(target.surface, useAgentFills.getState());
  return {
    status: "awaiting_user",
    text: `action ${action} is prepared and waits for the user, who sees it with ${filled} AI-filled field(s). ` +
      `Fields on ${target.surface} cannot change until the user acts; a change by the user cancels the preparation.`,
  };
}

/** 이 버튼이 준비되어 있는가. 버튼을 강조할 때 쓴다. */
export const useArmedAction = (name: string): boolean =>
  useArmedActions((armed) => armed[surfaceName(name)]?.action === name);
