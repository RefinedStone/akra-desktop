import { type RefObject, useEffect } from "react";

import { useUiStore } from "../session/uiStore";

/** 메뉴 밖을 누르거나, 창을 떠나거나, 명령 창 같은 것이 위에 뜨거나, Esc 를 누르면 메뉴를 닫는다. */
export function useMenuDismissal(menu: RefObject<HTMLElement | null>, onClose: () => void): void {
  const covered = useUiStore((state) => state.overlay !== null);
  useEffect(() => { if (covered) onClose(); }, [covered, onClose]);
  useEffect(() => {
    const close = (event: Event) => {
      if (event instanceof KeyboardEvent ? event.key !== "Escape" : menu.current?.contains(event.target as Node)) return;
      // 이 Esc 는 메뉴만 닫는다. 뒤에 열린 찾기 막대나 고른 스레드는 다음 Esc 의 것이다.
      if (event instanceof KeyboardEvent) event.stopPropagation();
      onClose();
    };
    window.addEventListener("pointerdown", close, true);
    window.addEventListener("keydown", close, true);
    window.addEventListener("blur", onClose);
    return () => {
      window.removeEventListener("pointerdown", close, true);
      window.removeEventListener("keydown", close, true);
      window.removeEventListener("blur", onClose);
    };
  }, [menu, onClose]);
}
