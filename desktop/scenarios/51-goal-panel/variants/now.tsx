// 비교의 기준이다: 지금 제품의 목표 패널을 펼친 화면이다. 시안을 고르면 지운다.
import { useEffect, useRef } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { useQuietStart } from "../shared";

export function GoalNow({ children }: VariantProps) {
  const root = useRef<HTMLDivElement>(null);
  useQuietStart();
  useEffect(() => {
    // 대화를 읽은 뒤에 단추가 생긴다. 한 번만 펼친다.
    const timer = window.setInterval(() => {
      const toggle = root.current?.querySelector<HTMLButtonElement>(".goal-toggle:has(.goal-state)");
      if (!toggle) return;
      window.clearInterval(timer);
      if (toggle.getAttribute("aria-expanded") === "false") toggle.click();
    }, 50);
    return () => window.clearInterval(timer);
  }, []);
  return <div ref={root} style={{ display: "contents" }}>{children}</div>;
}
