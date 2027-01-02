import { type KeyboardEvent, useRef } from "react";

/**
 * IME 조합을 끝내는 Enter 와 Tab 을 거른다. IME 는 compositionend 뒤에 같은 글쇠를 다시 보낼 수 있다: 그 글쇠를 뗄 때까지
 * 모두 조합의 글쇠이다. 줄을 바꾸는 글쇠는 한 번에 조합도 끝내고 줄도 바꾸므로 브라우저에 맡긴다. `props` 를 입력 칸에 주고, `onKeyDown` 의 처음에 `isCommitKey` 를 본다.
 */
export function useCompositionCommit() {
  const composing = useRef(false);
  const commitKey = useRef<string | null>(null);
  return {
    composing,
    isCommitKey(event: KeyboardEvent, newLine = false): boolean {
      if (event.code !== "Enter" && event.code !== "NumpadEnter" && event.code !== "Tab") return false;
      if (composing.current || event.nativeEvent.isComposing || event.keyCode === 229) {
        commitKey.current = event.code;
        return true;
      }
      if (commitKey.current !== event.code) return false;
      if (!newLine) event.preventDefault();
      return true;
    },
    props: {
      onCompositionStart: () => { composing.current = true; },
      onCompositionEnd: () => { composing.current = false; },
      // macOS 는 ⌘ 를 누른 채 뗀 글쇠의 keyup 을 보내지 않는다. 그때는 ⌘ 를 뗄 때 끝난다.
      onKeyUp: (event: KeyboardEvent) => { if (commitKey.current === event.code || event.key === "Meta") commitKey.current = null; },
      onBlur: () => { commitKey.current = null; },
    },
  };
}
