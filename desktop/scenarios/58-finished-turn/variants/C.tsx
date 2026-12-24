// 시안 C · 마지막 단계: 답 바로 앞의 단계만 그대로 보이고, 그 앞은 한 줄로 접는다.
import { Children, useState } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { WORK } from "../core";

export function WorkC({ children }: VariantProps) {
  const [open, setOpen] = useState(false);
  const blocks = Children.toArray(children);
  return <>
    <button type="button" className="activity-summary" aria-expanded={open} onClick={() => setOpen(!open)} data-testid="c58">
      {open ? "앞의 단계 접기" : `앞의 단계 ${WORK.length - 1}개 보기`}
    </button>
    {open ? blocks : blocks.slice(-2)}
  </>;
}
