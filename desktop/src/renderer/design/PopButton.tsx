// 누르면 위에 작은 창이 뜨는 단추이다. 위에 자리가 모자라고 아래가 더 넓으면 아래에 뜬다. 밖을 누르거나 Escape 를 누르면 닫힌다. 닫으면 내용은 사라진다.
import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";

const EDGE_PX = 8;
/** `.pop-panel` 이 단추에서 떨어진 거리이다. */
const GAP_PX = 6;

export function PopButton({ label, title, testId, className = "chip-button", disabled, onOpen, children }: {
  label: ReactNode; title: string; testId: string; className?: string; disabled?: boolean; onOpen?: (() => void) | undefined; children(close: () => void): ReactNode;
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
    // 누른 단추가 꺼지면 포커스가 body 로 가서 아래의 onKeyDown 이 Escape 를 받지 못한다.
    const unfocused = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.target !== document.body) return;
      event.stopPropagation();
      close();
    };
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("keydown", unfocused, true);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("keydown", unfocused, true);
    };
  }, [open]);
  // 좁은 칸에서는 창이 입력창의 오른쪽 끝을 넘지 않게 왼쪽으로 옮긴다. 입력창보다 넓으면 줄인다. 화면 좌표를 창에 걸린 배율로 나눈다.
  useLayoutEffect(() => {
    const bounds = panel.current?.closest(".composer")?.getBoundingClientRect();
    if (!open || !panel.current || !bounds) return;
    const { style, currentCSSZoom } = panel.current, zoom = currentCSSZoom || 1, room = `${(bounds.width - 2 * EDGE_PX) / zoom}px`;
    Object.assign(style, { minWidth: `min(220px, ${room})`, maxWidth: `min(340px, ${room})` });
    const over = panel.current.getBoundingClientRect().right - (bounds.right - EDGE_PX);
    if (over > 0) style.left = `${-over / zoom}px`;
  }, [open]);
  // 본문 칸을 넘은 부분은 상단 막대에 가려 누를 수 없다. 창은 그 칸 안에서만 커지고, 넘치면 창 안에서 스크롤한다.
  useLayoutEffect(() => {
    if (!open || !panel.current || !button.current) return;
    const area = panel.current.closest(".workspace-body")?.getBoundingClientRect() ?? { top: 0, bottom: window.innerHeight };
    const from = button.current.getBoundingClientRect();
    const above = from.top - area.top, below = area.bottom - from.bottom;
    const { style, currentCSSZoom } = panel.current;
    const down = panel.current.getBoundingClientRect().height + GAP_PX > above && below > above;
    if (down) Object.assign(style, { top: `calc(100% + ${GAP_PX}px)`, bottom: "auto" });
    // 화면 좌표를 창에 걸린 배율로 나눈다.
    style.maxHeight = `min(60vh, ${((down ? below : above) - GAP_PX - EDGE_PX) / (currentCSSZoom || 1)}px)`;
  }, [open]);
  return (
    <span className="picker" ref={root} onKeyDown={(event) => {
      if (event.key !== "Escape" || !open || event.nativeEvent.isComposing) return;
      event.stopPropagation();
      close();
    }}>
      <button ref={button} type="button" className={className} title={title} aria-label={title} aria-expanded={open} disabled={disabled} data-testid={testId} onClick={() => { if (!open) onOpen?.(); setOpen(!open); }}>{label}</button>
      {open && <div ref={panel} className="pop-panel" role="group" aria-label={title} data-testid={`${testId}-pop`}>{children(close)}</div>}
    </span>
  );
}
