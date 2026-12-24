// 사이드바에서 스레드를 여러 개 고른다. 누르는 방법은 운영체제의 목록과 같다: Ctrl(⌘) 은 하나를 더하거나 빼고, Shift 는 사이를 모두 고른다.
import { type KeyboardEvent, type MouseEvent, useCallback, useRef, useState } from "react";

import { useDesktopStore } from "../session/desktopStore";
import { MOD_KEY } from "../session/uiStore";
import { nextChoice } from "./threadStatus";

export const CHOOSE_KEYS = `${MOD_KEY}클릭, Shift+클릭`;

const NONE: ReadonlySet<string> = new Set();
const threadIdAt = (target: EventTarget) => (target instanceof Element ? target.closest<HTMLElement>("[data-thread-id]")?.dataset.threadId : undefined);

/** `listProps` 는 `data-thread-id` 가 있는 줄들을 담은 상자에 건다. */
export function useThreadChoice() {
  const [chosen, setChosen] = useState(NONE);
  const anchor = useRef<string | null>(null);
  const clear = useCallback(() => setChosen(NONE), []);
  const choose = useCallback((id: string) => { anchor.current = id; setChosen(new Set([id])); }, []);
  const onClickCapture = (event: MouseEvent<HTMLElement>) => {
    const id = threadIdAt(event.target);
    if (id === undefined) return;
    const keys = { mod: event.ctrlKey || event.metaKey, shift: event.shiftKey };
    if (!keys.mod && !keys.shift) {
      anchor.current = id;
      clear();
      return;
    }
    // 고르는 클릭은 스레드를 열지 않는다.
    event.stopPropagation();
    const order = [...event.currentTarget.querySelectorAll<HTMLElement>("[data-thread-id]")].map((row) => row.dataset.threadId!);
    setChosen(nextChoice(chosen, id, keys, order, anchor.current ?? useDesktopStore.getState().openThreadId));
    if (!keys.shift) anchor.current = id;
  };
  // 고르지 않은 줄의 메뉴를 열면 고른 것을 놓는다. 메뉴가 누구에게 하는 일인지 헷갈리지 않는다.
  const onContextMenuCapture = (event: MouseEvent<HTMLElement>) => {
    const id = threadIdAt(event.target);
    if (id !== undefined && !chosen.has(id)) clear();
  };
  // 줄의 메뉴와 이름 칸에서 누른 Esc 는 그것만 닫는다.
  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => { if (event.key === "Escape" && threadIdAt(event.target) !== undefined) clear(); };
  return { chosen, choose, clear, listProps: { onClickCapture, onContextMenuCapture, onKeyDown } };
}
