import { type KeyboardEvent, useRef } from "react";

/**
 * IME 조합을 끝내는 Enter 와 Tab 을 거른다. IME 는 compositionend 뒤에 같은 글쇠를 다시 보낼 수 있다: 그 글쇠를 뗄 때까지
 * 모두 조합의 글쇠이다. `props` 를 입력 칸에 주고, `onKeyDown` 의 처음에 `isCommitKey` 를 본다.
 */
export function useCompositionCommit() {
  const composing = useRef(false);
  const commitKey = useRef<string | null>(null);
  return {
    composing,
    isCommitKey(event: KeyboardEvent): boolean {
      if (event.code !== "Enter" && event.code !== "NumpadEnter" && event.code !== "Tab") return false;
      if (composing.current || event.nativeEvent.isComposing || event.keyCode === 229) {
        commitKey.current = event.code;
        return true;
      }
      if (commitKey.current !== event.code) return false;
      event.preventDefault();
      return true;
    },
    props: {
      onCompositionStart: () => { composing.current = true; },
      onCompositionEnd: () => { composing.current = false; },
      onKeyUp: (event: KeyboardEvent) => { if (commitKey.current === event.code) commitKey.current = null; },
      onBlur: () => { commitKey.current = null; },
    },
  };
}
