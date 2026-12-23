// 단추 아래에 뜨는 메뉴이다. 브라우저의 popover 라서 패널의 스크롤 영역에 잘리지 않고, 밖을 누르거나 Esc 를 누르면 닫힌다.
import { type ReactNode, useId, useRef, useState } from "react";
import { createPortal, flushSync } from "react-dom";

import { Icon, type IconName } from "./icons";

const GAP_PX = 4;

/** `children` 은 열 때만 그린다. 파일마다 메뉴가 있어도 목록이 무거워지지 않는다. */
export function PopMenu({ name, icon, testId, children }: { name: string; icon: IconName; testId: string; children(close: () => void): ReactNode }) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const opener = useRef<HTMLButtonElement>(null);
  const popup = useRef<HTMLDivElement>(null);
  const close = () => {
    popup.current?.hidePopover();
    opener.current?.focus();
  };
  return <>
    <button type="button" className="icon-button" ref={opener} popoverTarget={id} aria-haspopup="dialog" title={name} aria-label={name} data-testid={testId}>
      <Icon name={icon} size={15} />
    </button>
    {createPortal(
      <div className="menu pop-menu" role="dialog" aria-label={name} ref={popup} id={id} popover="auto" data-testid={`${testId}-list`}
        onBeforeToggle={(event) => { flushSync(() => setOpen(event.newState === "open")); }}
        onToggle={(event) => {
          if (event.newState !== "open" || !opener.current) return;
          // 단추의 오른쪽 끝에 맞춘다. 아래에 자리가 없으면 위에 연다.
          const from = opener.current.getBoundingClientRect(), size = event.currentTarget.getBoundingClientRect();
          const below = from.bottom + GAP_PX;
          const top = below + size.height <= window.innerHeight ? below : Math.max(GAP_PX, from.top - GAP_PX - size.height);
          Object.assign(event.currentTarget.style, { top: `${top}px`, left: `${Math.max(GAP_PX, from.right - size.width)}px`, visibility: "visible" });
        }}>
        {open && children(close)}
      </div>, document.body)}
  </>;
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
