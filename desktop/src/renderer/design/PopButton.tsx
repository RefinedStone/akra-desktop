// 누르면 위에 작은 창이 뜨는 단추이다. 밖을 누르거나 Escape 를 누르면 닫힌다. 닫으면 내용은 사라진다.
import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";

const EDGE_PX = 8;

export function PopButton({ label, title, testId, className = "chip-button", disabled, children }: {
  label: ReactNode; title: string; testId: string; className?: string; disabled?: boolean; children(close: () => void): ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLSpanElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const close = () => {
    setOpen(false);
    button.current?.focus();
  };
  useEffect(() => {
    if (!open) return;
    const outside = (event: PointerEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", outside, true);
    return () => document.removeEventListener("pointerdown", outside, true);
  }, [open]);
  // 좁은 칸에서는 창이 입력창의 오른쪽 끝을 넘지 않게 왼쪽으로 옮긴다.
  useLayoutEffect(() => {
    const bounds = panel.current?.closest(".composer")?.getBoundingClientRect();
    if (!open || !panel.current || !bounds) return;
    const over = panel.current.getBoundingClientRect().right - (bounds.right - EDGE_PX);
    if (over > 0) panel.current.style.left = `${-over}px`;
  }, [open]);
  return (
    <span className="picker" ref={root} onKeyDown={(event) => {
      if (event.key !== "Escape" || !open || event.nativeEvent.isComposing) return;
      event.stopPropagation();
      close();
    }}>
      <button ref={button} type="button" className={className} title={title} aria-label={title} aria-expanded={open} disabled={disabled} data-testid={testId} onClick={() => setOpen(!open)}>{label}</button>
      {open && <div ref={panel} className="pop-panel" role="group" aria-label={title} data-testid={`${testId}-pop`}>{children(close)}</div>}
    </span>
  );
}
