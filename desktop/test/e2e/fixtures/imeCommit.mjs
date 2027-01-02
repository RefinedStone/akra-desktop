// 한글 IME 가 조합을 끝내며 같은 글쇠를 다시 보내는 순서를 흉내 낸다. 돌려준 값은 각 keydown 의 기본 동작이 남았는지이다.
export const commitComposition = (input, code = "Enter", keys = {}, repeats = 0) => input.evaluate((element, [code, keys, repeats]) => {
  const key = code === "NumpadEnter" ? "Enter" : code;
  const bubble = { bubbles: true, cancelable: true, ...keys };
  element.dispatchEvent(new CompositionEvent("compositionstart", bubble));
  const composingDown = element.dispatchEvent(new KeyboardEvent("keydown", {
    ...bubble, key: "Process", code, keyCode: 229, isComposing: true,
  }));
  element.dispatchEvent(new CompositionEvent("compositionend", { ...bubble, data: "가" }));
  const trailingDown = element.dispatchEvent(new KeyboardEvent("keydown", { ...bubble, key, code }));
  for (let i = 0; i < repeats; i += 1) {
    const repeatedDown = element.dispatchEvent(new KeyboardEvent("keydown", { ...bubble, key, code, repeat: true }));
    if (repeatedDown !== trailingDown) throw new Error("Repeated IME commit key changed its default action");
  }
  element.dispatchEvent(new KeyboardEvent("keyup", { ...bubble, key, code }));
  return { composingDown, trailingDown };
}, [code, keys, repeats]);
