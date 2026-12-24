// 시안 B · 안내 창: 처음 한 번 창이 뜬다. 한 단계씩 넘기며 준비하고, 끝나면 다시 보이지 않는다.
import { useState } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { checksOf, LEAVE } from "../core";
import { Row } from "../shared";

export function StartB({ stage }: VariantProps) {
  const checks = checksOf(stage);
  const steps = [checks.slice(0, 2), checks.slice(2, 3), checks.slice(3)];
  const titles = ["Akra 와 Codex", "로그인", "작업 폴더"];
  const [step, setStep] = useState(Math.max(0, steps.findIndex((group) => group.some((check) => check.state !== "ok"))));
  return <div className="c57-shade" data-testid="c57"><section className="c57-window" role="dialog" aria-label="Akra 시작 안내">
    <h2>{titles[step]}</h2>
    <ul className="c57-rows">{steps[step]!.map((check) => <Row key={check.id} check={check} primary />)}</ul>
    {step === 2 && <p className="c57-foot">{LEAVE}</p>}
    <div className="c57-steps"><button type="button" className="button">건너뛰기</button><span>{step + 1} / 3</span>
      <button type="button" className="button" disabled={step === 2} onClick={() => setStep(step + 1)}>다음</button></div>
  </section></div>;
}
