// 시안 A · 한 줄: 과정 전체를 한 줄로 접는다. 누르면 지금 화면 그대로 펴진다.
import { useState } from "react";

import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { COMMAND_COUNT } from "../core";

export function WorkA({ children }: VariantProps) {
  const [open, setOpen] = useState(false);
  return <>
    <button type="button" className="activity-summary" aria-expanded={open} onClick={() => setOpen(!open)} data-testid="c58">
      <Icon name={open ? "chevronDown" : "chevronRight"} size={12} />
      <span>작업 과정 · 명령 {COMMAND_COUNT}개 실행 · 실패 1</span>
    </button>
    {open && children}
  </>;
}
