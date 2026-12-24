// 시안 B · 단계 목록: 모델이 쓴 글의 첫 문장이 한 줄씩 있다. 한 줄을 누르면 그 단계의 명령이 펴진다.
import { useState } from "react";

import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { WORK } from "../core";

export function WorkB(_: VariantProps) {
  const [open, setOpen] = useState(-1);
  return <ol className="steps">
    {WORK.map(({ say, commands }, step) => <li key={step} className="step">
      <button type="button" className="step-line" aria-expanded={open === step} onClick={() => setOpen(open === step ? -1 : step)} {...(step === 0 && { "data-testid": "c58" })}>
        <span className="step-verb">{step + 1}</span>
        <span>{say.split(". ")[0]!.replace(/\.$/, "")}</span>
        <span className="step-duration">명령 {commands.length}개</span>
        <Icon name={open === step ? "chevronDown" : "chevronRight"} size={12} />
      </button>
      {open === step && <pre className="step-output">{commands.join("\n")}</pre>}
    </li>)}
  </ol>;
}
