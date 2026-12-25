import { type KeyboardEvent, type ReactNode, type RefObject, useLayoutEffect, useRef } from "react";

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
 * 보지 못한 명령을 허용한다. 바탕을 누르면 닫는다.
 */
export function Overlay({ close, className = "overlay", dialog: given, children }: {
  close(): void; className?: string; dialog?: RefObject<HTMLDialogElement | null>; children: ReactNode;
}) {
  const own = useRef<HTMLDialogElement>(null);
  const dialog = given ?? own;
  useLayoutEffect(() => {
    const node = dialog.current!;
    node.showModal();
    return () => node.close();
  }, [dialog]);
  return (
    <dialog ref={dialog} className={className} role="presentation" onClick={close} onKeyDown={keepTabInside}
      onCancel={event => { event.preventDefault(); close(); }}>
      {children}
    </dialog>
  );
}
