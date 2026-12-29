// 한글 IME 가 조합을 끝내며 같은 글쇠를 다시 보내는 순서를 흉내 낸다. 돌려준 값은 각 keydown 의 기본 동작이 남았는지이다.
export const commitComposition = (input, code = "Enter", keys = {}) => input.evaluate((element, [key, keys]) => {
  const bubble = { bubbles: true, cancelable: true, ...keys };
  element.dispatchEvent(new CompositionEvent("compositionstart", bubble));
  const composingDown = element.dispatchEvent(new KeyboardEvent("keydown", {
    ...bubble, key: "Process", code: key, keyCode: 229, isComposing: true,
  }));
  element.dispatchEvent(new CompositionEvent("compositionend", { ...bubble, data: "가" }));
  const trailingDown = element.dispatchEvent(new KeyboardEvent("keydown", { ...bubble, key, code: key }));
  element.dispatchEvent(new KeyboardEvent("keyup", { ...bubble, key, code: key }));
  return { composingDown, trailingDown };
}, [code, keys]);
