// 사이드바에서 스레드를 여러 개 고른다. 누르는 방법은 운영체제의 목록과 같다: Ctrl(⌘) 은 하나를 더하거나 빼고, Shift 는 사이를 모두 고른다.
import { type MouseEvent, useCallback, useEffect, useRef, useState } from "react";

import { t } from "../../shared/i18n";
import { useDesktopStore } from "../session/desktopStore";
import { MOD_KEY } from "../session/uiStore";
import { nextChoice } from "./threadStatus";

export const CHOOSE_KEYS = t("sidebar.chooseKeys", { key: MOD_KEY });

const NONE: ReadonlySet<string> = new Set();
const threadIdAt = (target: EventTarget) => (target instanceof Element ? target.closest<HTMLElement>("[data-thread-id]")?.dataset.threadId : undefined);

/** `listProps` 는 `data-thread-id` 가 있는 줄들을 담은 상자에 건다. 고른 것을 보이는 줄에는 `data-choice` 를 단다. */
export function useThreadChoice() {
  const [chosen, setChosen] = useState(NONE);
  const anchor = useRef<string | null>(null);
  const clear = useCallback(() => setChosen(NONE), []);
  const drop = (ids: readonly string[]) => setChosen((now) => new Set([...now].filter((id) => !ids.includes(id))));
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
  // 메뉴로 고르기 시작하면 포커스는 본문에 있다. 메뉴, 이름 칸, 입력창에서 누른 Esc 는 그곳의 일이다.
  const choosing = chosen.size > 0;
  useEffect(() => {
    if (!choosing) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && event.target instanceof Element && (event.target === document.body || event.target.closest("[data-thread-id], [data-choice]"))) {
        event.stopPropagation();
        clear();
      }
    };
    // 메뉴(window 의 capture)보다 뒤에, 찾기 막대(window)보다 먼저 받는다.
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [choosing, clear]);
  return { chosen, choose, clear, drop, listProps: { onClickCapture, onContextMenuCapture } };
}
