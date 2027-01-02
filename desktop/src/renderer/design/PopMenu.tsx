// 단추 아래에 뜨는 메뉴이다. 브라우저의 popover 라서 패널의 스크롤 영역에 잘리지 않고, 밖을 누르거나 Esc 를 누르면 닫힌다.
import { type KeyboardEvent, type MouseEvent, type ReactNode, useEffect, useId, useRef, useState } from "react";
import { createPortal, flushSync } from "react-dom";

import { Icon, type IconName } from "./icons";
import { matchZoom } from "./matchZoom";

const GAP_PX = 4;

/** `children` 은 열 때만 그린다. 파일마다 메뉴가 있어도 목록이 무거워지지 않는다. */
export function PopMenu({ name, label = false, icon, testId, children }: { name: string; /** 이름을 단추에 글로도 보인다. */ label?: boolean; icon: IconName; testId: string; children(close: () => void): ReactNode }) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const opener = useRef<HTMLButtonElement>(null);
  const popup = useRef<HTMLDivElement>(null);
  const close = () => {
    popup.current?.hidePopover();
    opener.current?.focus();
  };
  // 이 Esc 는 메뉴만 닫는다 (닫는 일은 브라우저가 한다). 뒤에 열린 찾기 막대는 다음 Esc 가 닫는다.
  const ownEscape = (event: KeyboardEvent) => { if (event.key === "Escape" && open) event.stopPropagation(); };
  // 누른 단추가 메뉴에서 사라지면(목록에서 빼기) 포커스가 body 로 가서 ownEscape 가 Escape 를 받지 못한다.
  useEffect(() => {
    if (!open) return;
    const unfocused = (event: globalThis.KeyboardEvent) => { if (event.key === "Escape" && event.target === document.body) event.stopPropagation(); };
    document.addEventListener("keydown", unfocused, true);
    return () => document.removeEventListener("keydown", unfocused, true);
  }, [open]);
  return <>
    <button type="button" onKeyDown={ownEscape} className={label ? "ghost pop-menu-label" : "icon-button"} ref={opener} popoverTarget={id} aria-haspopup="dialog" title={name} aria-label={name} data-testid={testId}>
      {label && name}<Icon name={icon} size={label ? 12 : 15} />
    </button>
    {createPortal(
      <div className="menu pop-menu" role="dialog" aria-label={name} ref={popup} id={id} popover="auto" data-testid={`${testId}-list`} onKeyDown={ownEscape}
        onBeforeToggle={(event) => {
          // 닫을 때 내용을 먼저 지우므로 브라우저가 포커스를 돌려주지 못한다.
          const focused = document.activeElement;
          if (event.newState === "closed" && (focused === document.body || event.currentTarget.contains(focused))) opener.current?.focus();
          flushSync(() => setOpen(event.newState === "open"));
        }}
        onToggle={(event) => {
          if (event.newState !== "open" || !opener.current) return;
          // 단추의 오른쪽 끝에 맞춘다. 아래에 자리가 없으면 위에 연다.
          const zoom = matchZoom(event.currentTarget, opener.current);
          const from = opener.current.getBoundingClientRect(), size = event.currentTarget.getBoundingClientRect();
          const below = from.bottom + GAP_PX;
          const top = below + size.height <= window.innerHeight ? below : Math.max(GAP_PX, from.top - GAP_PX - size.height);
          Object.assign(event.currentTarget.style, { top: `${top / zoom}px`, left: `${Math.max(GAP_PX, from.right - size.width) / zoom}px`, visibility: "visible" });
          // 지금 있는 항목이 있으면 그 자리에서 연다.
          event.currentTarget.querySelector<HTMLElement>("[aria-current]")?.focus();
        }}>
        {open && children(close)}
      </div>, document.body)}
  </>;
}

/** 줄을 오른쪽 클릭하면 그 줄의 메뉴를 연다. 누른 단추를 떼면 브라우저가 새로 뜬 메뉴를 닫는다. macOS 는 떼기 전에, Windows 는 뗀 뒤에 이 사건을 준다. */
export function openOnRightClick(event: MouseEvent, open: () => void): void {
  event.preventDefault();
  const later = () => setTimeout(open);
  if (event.buttons === 0) later();
  else window.addEventListener("pointerup", later, { once: true });
}

/** 켜고 끄는 항목이면 `on` 을 준다. */
export function MenuItem({ on, icon, disabled, testId, onClick, children }: {
  on?: boolean; icon?: IconName; disabled?: boolean; testId?: string; onClick(): void; children: ReactNode;
}) {
  return (
    <button type="button" aria-pressed={on} disabled={disabled} data-testid={testId} onClick={onClick}>
      <span className="menu-check">{on ? <Icon name="check" size={12} /> : icon && <Icon name={icon} size={12} />}</span>{children}
    </button>
  );
}
