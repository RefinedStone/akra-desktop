// 대화 안의 모델이 허용한 입력 칸을 채운다 (plan 36 §5.4). React 의 onChange 가 사용자 입력과 같은 길로 상태를 바꾸도록
// 요소 종류에 맞는 사건을 보낸다. 허용 목록의 칸은 값이 바뀌어도 요청을 보내지 않으므로 채우기도 요청이 없다 (§5.3).
// 채운 칸은 "AI 입력" 표시와 되돌리기를 가진다 (AgentFillMark). 표시는 채운 뒤의 값과 판(`valueRevision`: 편집 대상
// `AgentElement.target` 과 값)에 묶인다. 사용자가 고치거나, 코드가 값을 바꾸거나, 편집기가 다른 대상을 열면 표시가 없어진다.
// 그래서 되돌리기는 다른 대상의 값을 덮지 않는다.
import { create } from "zustand";
import type { UiCallAnswer } from "../../shared/agentUi";
import { collectAgentElements, exportedValue, findAgentElement, SNAPSHOT_TEXT_BUDGET, surfacesOf, valueRevision, valueText, type AgentElement } from "./collector";

/** 사용자가 이 시간 안에 그 칸에 입력했고 포커스가 그 칸에 있으면 모델은 덮지 못한다 (`user_editing`). */
export const USER_EDITING_MS = 1_500;

/** 채운 칸의 표시이다. `previous` 는 모델이 처음 채우기 전의 값, `filled` 와 `revision` 은 모델이 마지막으로 넣은 값과 그 판이다. */
export interface AgentFillMarkState {
  readonly previous: string;
  readonly filled: string;
  readonly revision: string;
}

export const useAgentFills = create<Readonly<Record<string, AgentFillMarkState>>>(() => ({}));

type FormLike = Element & {
  value: string;
  readonly readOnly?: boolean;
  readonly maxLength?: number;
  readonly multiple?: boolean;
  readonly options?: ArrayLike<{ readonly value: string }>;
  click(): void;
};

let filling = false;
const lastUserInput = new WeakMap<Element, number>();
// An IME composition can remain active without input events for longer than USER_EDITING_MS.
const composing = new WeakSet<Element>();
let armedCheck: (surface: string) => boolean = () => false;

/** 모델의 채우기가 사건을 보내는 중이면 true 이다. 화면 사건(AU7)은 이 값으로 actor 를 `agent` 로 적는다. */
export const isAgentFilling = (): boolean => filling;

/** IME composition protects the active field and all enclosing agent surfaces. */
export function isSurfaceComposing(surface: string): boolean {
  const active = globalThis.document?.activeElement;
  return !!active && composing.has(active) && surfacesOf(active).includes(surface);
}

/** 준비(armed)는 AU6 이 구현한다. 준비된 버튼이 있는 surface 의 칸은 모델이 채우지 못한다 (§5.5). */
export function setArmedCheck(check: (surface: string) => boolean): void {
  armedCheck = check;
}

/** 칸의 값을 모델이 읽고 쓰는 글로 낸다. checkbox 와 radio 는 `checked` 또는 `unchecked` 이다. */
const currentValue = (target: AgentElement): string =>
  target.checked !== null ? (target.checked ? "checked" : "unchecked") : target.value ?? "";


/** 표시가 지금 칸을 가리키는가: 값과 판(편집 대상 포함)이 모델이 넣은 그대로이다. */
const markHolds = (mark: AgentFillMarkState, target: AgentElement | null): target is AgentElement =>
  target !== null && currentValue(target) === mark.filled && valueRevision(target) === mark.revision;

export function clearFillMark(name: string): void {
  if (!(name in useAgentFills.getState())) return;
  useAgentFills.setState((marks) => Object.fromEntries(Object.entries(marks).filter(([key]) => key !== name)), true);
}

/** 칸이 사라졌거나, 값이 모델이 넣은 값과 다르거나, 편집 대상이 바뀌면 표시를 지운다. 표시가 그릴 때마다 부른다. */
export function checkFillMark(name: string, root?: ParentNode): void {
  const mark = useAgentFills.getState()[name];
  // React 는 이산 사건의 effect 를 사건 안에서 바로 돌린다. 모델이 채우는 중의 값은 아직 `filled` 에 없다.
  if (!mark || filling) return;
  if (!markHolds(mark, findAgentElement(name, root))) clearFillMark(name);
}

/** 사용자의 입력이다. 모델이 보낸 사건은 `filling` 으로 거른다. 그 칸의 "AI 입력" 표시를 지운다. */
export function handleUserInput(event: Pick<Event, "target">, now = Date.now()): void {
  const target = event.target as Element | null;
  if (filling || !target) return;
  lastUserInput.set(target, now);
  if (Object.keys(useAgentFills.getState()).length === 0) return;
  const name = collectAgentElements().find((element) => element.element === target)?.name;
  if (name) clearFillMark(name);
}

export function handleCompositionStart(event: Pick<Event, "target">, now = Date.now()): void {
  const target = event.target as Element | null;
  if (filling || !target) return;
  composing.add(target);
  handleUserInput(event, now);
}

export function handleCompositionEnd(event: Pick<Event, "target">, now = Date.now()): void {
  const target = event.target as Element | null;
  if (filling || !target) return;
  composing.delete(target);
  handleUserInput(event, now);
}

function clearComposition(event: Pick<Event, "target">): void {
  if (event.target) composing.delete(event.target as Element);
}

globalThis.document?.addEventListener("compositionstart", handleCompositionStart, true);
globalThis.document?.addEventListener("compositionend", handleCompositionEnd, true);
globalThis.document?.addEventListener("focusout", clearComposition, true);
globalThis.document?.addEventListener("input", handleUserInput, true);
globalThis.document?.addEventListener("change", handleUserInput, true);

function setNativeValue(element: FormLike, value: string): void {
  // React 는 요소 자신의 value 를 감싸서 바뀐 값을 추적한다. prototype 의 setter 로 넣어야 onChange 가 바뀐 값을 본다.
  const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(element), "value")?.set;
  if (setter) setter.call(element, value);
  else element.value = value;
}

/** 요소 종류에 맞는 사건으로 값을 넣는다. 넣지 못하면 이유를 돌려준다. */
function applyValue(target: AgentElement, next: string): string | null {
  const element = target.element as FormLike;
  if (target.checked !== null) {
    if (next !== "checked" && next !== "unchecked") return "value must be checked or unchecked for this field.";
    if (target.type === "radio" && next === "unchecked") return "A radio button is cleared by checking another one.";
    if (target.checked !== (next === "checked")) element.click();
    return null;
  }
  if (target.type === "select") {
    if (element.multiple) return "Multi-select fields cannot be filled.";
    if (!Array.from(element.options ?? []).some((option) => option.value === next)) return `The field has no option ${JSON.stringify(next)}.`;
    setNativeValue(element, next);
    element.dispatchEvent(new Event("change", { bubbles: true }));
    return null;
  }
  if ((element.maxLength ?? -1) > 0 && next.length > element.maxLength!) return `The field takes at most ${element.maxLength} characters.`;
  setNativeValue(element, next);
  element.dispatchEvent(new Event("input", { bubbles: true }));
  return null;
}

const denied = (text: string): UiCallAnswer => ({ status: "denied", text });

/**
 * `ui_fill {field, value, expected?, expected_revision?, mode?}` 이다. 판단은 바로 끝나고 요청을 보내지 않는다. 긴 값은
 * 글을 다시 보내지 않고 답이나 snapshot 의 `revision` 을 `expected_revision` 으로 돌려주어 견준다 (#3186 과 같은 판).
 */
export function fillField(args: Readonly<Record<string, unknown>>, root?: ParentNode, now = Date.now()): UiCallAnswer {
  const { field, value, expected, expected_revision: expectedRevision } = args;
  const mode = args.mode ?? "replace";
  if (typeof field !== "string" || typeof value !== "string" || (mode !== "replace" && mode !== "append")) {
    return denied("field and value must be text, mode replace or append.");
  }
  const target = findAgentElement(field, root);
  if (!target || target.kind !== "field") return denied(`No allowed field is named ${field}.`);
  if (target.secret) return denied("Password and file fields cannot be filled.");
  if (target.disabled || (target.element as FormLike).readOnly) return denied("The field is disabled.");
  if (surfacesOf(target.element).some((surface) => armedCheck(surface))) {
    return { status: "armed", text: "A prepared button waits for the user on this surface. Its fields cannot change." };
  }
  const before = currentValue(target);
  // 모델은 내보낸 값(주소는 query 를 뺀 값)만 읽었다. `expected` 는 그것과 견준다. 되돌리기와 이어 쓰기는 전체 값을 쓴다.
  const read = target.checked !== null ? before : exportedValue(target) ?? "";
  if ((typeof expected === "string" && expected !== read) || (typeof expectedRevision === "string" && expectedRevision !== valueRevision(target))) {
    // ui_snapshot 의 stale 과 같은 모양이다 (#3186). 긴 값은 JSON 예산 안에서 잘림 표시와 판을 싣는다.
    return {
      status: "stale",
      text: `The field changed (revision now ${valueRevision(target)}). Current value: ${valueText(target, true, SNAPSHOT_TEXT_BUDGET)}`,
    };
  }
  if (globalThis.document?.activeElement === target.element &&
    (composing.has(target.element) || now - (lastUserInput.get(target.element) ?? -Infinity) < USER_EDITING_MS)) {
    return { status: "user_editing", text: "The user is typing in this field. Read it again later." };
  }
  if (mode === "append" && (target.checked !== null || target.type === "select")) return denied("append works only for text fields.");
  filling = true;
  let problem: string | null;
  try {
    problem = applyValue(target, mode === "append" ? before + value : value);
  } finally {
    filling = false;
  }
  if (problem) return denied(problem);
  const after = findAgentElement(field, root) ?? target;
  const mark = useAgentFills.getState()[field];
  // 같은 대상에 이어 채우면 처음 값을 지킨다. 대상이 바뀐 뒤의 채우기는 새 표시이다.
  const previous = mark && markHolds(mark, target) ? mark.previous : before;
  useAgentFills.setState({ [field]: { previous, filled: currentValue(after), revision: valueRevision(after) } });
  return { status: "done", text: `field ${field} ${valueText(after, false)} revision=${valueRevision(after)}` };
}

/**
 * 사용자가 누른 되돌리기이다. 모델이 처음 채우기 전의 값을 사용자 입력과 같은 길로 넣는다. 칸의 값이나 편집 대상이 모델이
 * 넣은 때와 다르면 아무 값도 넣지 않는다.
 */
export function undoFill(name: string, root?: ParentNode): void {
  const mark = useAgentFills.getState()[name];
  if (!mark) return;
  const target = findAgentElement(name, root);
  if (!markHolds(mark, target) || target.kind !== "field" || target.secret || target.disabled || (target.element as FormLike).readOnly) {
    clearFillMark(name);
    return;
  }
  // A temporarily missing select option (or a changed length limit) can be
  // restored later. Do not discard the only undo record on a rejected write.
  if (applyValue(target, mark.previous) === null) clearFillMark(name);
}
