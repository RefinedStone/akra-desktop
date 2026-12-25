import { type KeyboardEvent, type ReactNode, useEffect, useLayoutEffect, useRef } from "react";
import { useUiStore } from "../session/uiStore";
import { useReturnFocus } from "./useReturnFocus";

/** `Tab` 이 창의 끝에서 창 밖으로 나가지 않고 처음으로 돌아간다. */
export function keepTabInside(event: KeyboardEvent<HTMLElement>): void {
  if (event.key !== "Tab" || event.defaultPrevented) return;
  const items = [...event.currentTarget.querySelectorAll<HTMLElement>(
    "button, input, select, textarea, a[href], summary, [tabindex]",
  )].filter(item => !item.matches(":disabled") && item.tabIndex >= 0 && item.getClientRects().length);
  const first = items[0], last = items.at(-1);
  if (first && last && document.activeElement === (event.shiftKey ? first : last)) {
    event.preventDefault();
    (event.shiftKey ? last : first).focus();
  }
}

/**
 * 명령 창처럼 화면 위에 뜨는 창의 바탕이다. `showModal` 은 뒤의 화면을 막는다: 가려진 승인 단추로 `Tab` 이 가면 `Enter` 가
 * 보지 못한 명령을 허용한다. 바탕을 누르면 닫는다. 닫히면 포커스를 열기 전의 자리로 돌려준다.
 */
export function Overlay({ close, className = "overlay", children }: { close(): void; className?: string; children: ReactNode }) {
  const giveBackFocus = useReturnFocus(true);
  const dialog = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const node = dialog.current!;
    node.showModal();
    return () => node.close();
  }, []);
  // 줄을 고르거나 단축키를 눌러 다른 것이 이어서 열려도, 그것이 이 창 앞의 자리를 기억하게 그리기 전에 돌려준다.
  // 창이 열려 있는 동안 그 자리는 막혀 있으므로 창을 먼저 닫는다.
  useEffect(() => useUiStore.subscribe((now, before) => {
    if (now.overlay === before.overlay) return;
    dialog.current?.close();
    giveBackFocus();
  }), [giveBackFocus]);
  return (
    <dialog ref={dialog} className={className} role="presentation" onClick={close} onKeyDown={keepTabInside}
      onCancel={event => { event.preventDefault(); close(); }}>
      {children}
    </dialog>
  );
}
