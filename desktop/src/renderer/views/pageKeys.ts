// 보낸 뒤에도 포커스는 입력창에 있다. 거기에서 누른 PageUp 과 PageDown 은 그 대화를 넘긴다. Ctrl+A 는 누른 글만 고른다.

import { STEP_QUESTION } from "../conversation/questionNav";

/** 한 번에 넘기는 화면의 비율이다. 읽던 줄이 조금 남는다. */
const PAGE_STEP = 0.9;

export function scrollConversationByKey(event: KeyboardEvent): void {
  if ((event.key !== "PageUp" && event.key !== "PageDown") || event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return;
  // 조합하는 중에는 입력기가 후보를 넘기는 키이다.
  if (event.isComposing || event.keyCode === 229) return;
  const input = event.target;
  // 쓰던 글이 입력창 안에서 스크롤되면 그 글을 넘긴다.
  if (!(input instanceof HTMLTextAreaElement) || !input.closest(".composer") || input.scrollHeight > input.clientHeight + 1) return;
  // 스레드와 dot 의 대화가 함께 보일 수 있다. 입력창과 같은 칸의 대화만 넘긴다. dot 창에는 칸이 없다.
  const view = (input.closest("main, aside") ?? document).querySelector(".conversation");
  if (!view) return;
  event.preventDefault();
  view.scrollBy({ top: view.clientHeight * (event.key === "PageUp" ? -PAGE_STEP : PAGE_STEP) });
}

/** Alt+↑ 와 Alt+↓ 는 대화의 앞 질문과 다음 질문으로 간다. 쓰던 글과 포커스는 그대로이다. */
export function stepQuestionByKey(event: KeyboardEvent): void {
  if (!event.altKey || (event.key !== "ArrowUp" && event.key !== "ArrowDown") || event.ctrlKey || event.metaKey || event.shiftKey || event.defaultPrevented || event.isComposing) return;
  const target = event.target;
  // 터미널에서는 셸의 키이고, 목록 상자에서는 여는 키이고, macOS 에서는 쓰던 글의 문단을 옮기는 키이다.
  if (target instanceof HTMLSelectElement || (target instanceof Element && target.closest(".terminal-body"))
    || (navigator.userAgent.includes("Mac") && target instanceof HTMLTextAreaElement && target.value !== "")) return;
  // 옆 칸의 dot 과 이야기하는 중이면 뒤의 대화를 옮기지 않는다.
  if (target instanceof Element && target.closest("aside")?.querySelector(".conversation")) return;
  if (document.querySelector("dialog:modal")) return;
  if (!window.dispatchEvent(new CustomEvent(STEP_QUESTION, { cancelable: true, detail: event.key === "ArrowUp" ? -1 : 1 }))) event.preventDefault();
}

/** Ctrl+A 가 한 번에 고르는 글이다. 대화 전체는 없다: 긴 대화는 화면 근처의 턴만 그리므로 일부만 고르게 된다. `[data-code]` 는 변경 보기의 한쪽이다. */
const TEXTS = "pre:not([data-diff]), [data-code], .markdown, .diff-lines, .user-message, .dot-bubble-me, .answer-document-text, .diff-file";

/** 마지막으로 누른 곳이다. 고른 글을 다시 누르면 선택이 없어져서 선택으로는 모른다. 변경 보기의 글은 shadow DOM 안에 있다. */
let pressed: { target: EventTarget | null; inner: EventTarget | undefined } | null = null;
export const notePressed = (event: Event): void => { pressed = { target: event.target, inner: event.composedPath()[0] }; };

function textAround(node: Node | null): Element | null {
  for (let at = node; at; at = at.parentNode ?? (at instanceof ShadowRoot ? at.host : null)) if (at instanceof Element && at.matches(TEXTS)) return at;
  return null;
}

/**
 * 입력창 밖의 Ctrl+A 는 창 전체가 아니라 마지막으로 누른 글을 고른다. 이미 그 글을 모두 골랐으면 그것을 담은 글로 넓힌다. 고를 글이 없는
 * 곳에서는 아무것도 고르지 않는다: 버튼과 목록의 글이 섞인 것은 쓸 곳이 없다.
 */
export function selectTextByKey(event: KeyboardEvent): void {
  if (event.code !== "KeyA" || !(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey || event.defaultPrevented) return;
  const focused = event.target, selection = getSelection();
  if (!(focused instanceof HTMLElement) || !selection || focused.matches("input, textarea") || focused.isContentEditable) return;
  event.preventDefault();
  // 누른 뒤에 포커스가 그 글의 밖으로 갔으면 포커스가 있는 곳을 본다.
  const nearest = textAround(pressed?.target instanceof Node && pressed.inner instanceof Node && focused.contains(pressed.target) ? pressed.inner : focused);
  const { anchorNode, anchorOffset, focusNode, focusOffset } = selection;
  const whole = anchorNode === focusNode && anchorOffset === 0 && focusOffset === anchorNode?.childNodes.length ? anchorNode : null;
  let text = nearest;
  for (let at = nearest; at && whole; at = textAround(at.parentNode)) if (at === whole) text = textAround(at.parentNode) ?? at;
  if (text) selection.selectAllChildren(text);
}
