// 왼쪽 가장자리의 손잡이로 폭을 바꾸는 오른쪽 칸의 폭이다. 오른쪽 패널과 dot 옆 칸이 쓴다. 바꾼 폭은 앱을 다시 열어도 남는다.
import { type ComponentProps, useCallback, useState } from "react";

import { t } from "../../shared/i18n";

const KEY_STEP_PX = 24;

export function useResizableWidth(name: string, initial: number, min: number, max: number): [number, ComponentProps<"div">] {
  const key = `akra:column-width:${name}`;
  const clamp = (value: number) => Math.min(max, Math.max(min, Math.round(value)));
  const [width, setWidth] = useState(() => {
    try { return clamp(Number(localStorage.getItem(key)) || initial); } catch { return initial; }
  });
  const keep = (value: number) => {
    setWidth(value);
    try { localStorage.setItem(key, String(value)); } catch { /* 저장하지 못하면 이 칸을 닫을 때까지만 쓴다. */ }
  };
  /** 좁은 창에서는 칸이 정한 폭보다 좁게 보인다. 보이는 폭에서 시작해야 손잡이가 바로 따라온다. */
  const shown = (handle: HTMLElement) => handle.parentElement?.offsetWidth ?? width;
  const [shownWidth, setShownWidth] = useState(width);
  const watch = useCallback((handle: HTMLDivElement | null) => {
    const column = handle?.parentElement;
    if (!column) return;
    const observer = new ResizeObserver(() => setShownWidth(column.offsetWidth));
    observer.observe(column);
    return () => observer.disconnect();
  }, []);
  return [width, {
    ref: watch,
    role: "separator", tabIndex: 0, title: t("design.resizeHint"),
    "aria-label": t("design.paneWidth"), "aria-orientation": "vertical", "aria-valuenow": shownWidth, "aria-valuemin": min, "aria-valuemax": max,
    onDoubleClick: () => keep(initial),
    onKeyDown: (event) => {
      const step = event.key === "ArrowLeft" ? KEY_STEP_PX : event.key === "ArrowRight" ? -KEY_STEP_PX : 0;
      if (!step || event.ctrlKey || event.metaKey || event.altKey) return;
      event.preventDefault();
      keep(clamp(shown(event.currentTarget) + step));
    },
    onPointerDown: (event) => {
      // 포인터를 손잡이에 잡아 둔다. 브라우저 페이지 위로 끌어도 이동과 놓기 이벤트를 여기서 받는다.
      const handle = event.currentTarget;
      handle.setPointerCapture(event.pointerId);
      const startX = event.clientX;
      const startWidth = shown(handle);
      let dragged: number | null = null;
      const onMove = (move: PointerEvent) => {
        if (dragged === null && move.clientX === startX) return;
        dragged = clamp(startWidth + startX - move.clientX);
        setWidth(dragged);
      };
      const onUp = () => {
        handle.removeEventListener("pointermove", onMove);
        handle.removeEventListener("pointerup", onUp);
        handle.removeEventListener("pointercancel", onUp);
        if (dragged !== null) keep(dragged);
      };
      handle.addEventListener("pointermove", onMove);
      handle.addEventListener("pointerup", onUp);
      handle.addEventListener("pointercancel", onUp);
    },
  }];
}
