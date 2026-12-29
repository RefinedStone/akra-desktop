// 설정 창의 "대화와 AI" 묶음에 줄 다섯 개를 더한다. 창과 줄의 모양은 제품의 것이다 (`views/SettingsDialog.tsx`).
import { useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { EFFORTS, ENGINES, MODELS, setEngine, setPlanChoice, useEngines } from "../engines";

function PlanRow() {
  const plan = useEngines((state) => state.plan);
  const pick = (label: string, value: string, options: readonly string[], change: (next: string) => void) => (
    <select aria-label={label} value={value} onChange={(event) => change(event.target.value)}>{options.map((each) => <option key={each}>{each}</option>)}</select>
  );
  return (
    <div className="settings-row" data-testid="engine-plan">
      <div className="settings-text"><span>기획</span><span className="muted">{plan ? "늘 이 모델과 effort 로 기획합니다." : "Akra 가 문제의 어려움을 보고 모델과 effort 를 고릅니다."} dot 과 Tunnel 에는 맡기지 않습니다.</span></div>
      <div className="fx-plan">
        {plan && <>{pick("기획 모델", plan.model, MODELS, (model) => setPlanChoice({ ...plan, model }))}{pick("기획 effort", plan.effort, EFFORTS, (effort) => setPlanChoice({ ...plan, effort }))}</>}
        <div className="segmented">
          <button type="button" className={plan ? undefined : "selected"} aria-pressed={!plan} onClick={() => setPlanChoice(null)}>자동</button>
          <button type="button" className={plan ? "selected" : undefined} aria-pressed={!!plan} onClick={() => setPlanChoice(plan ?? { model: MODELS[0]!, effort: "high" })}>직접 고르기</button>
        </div>
      </div>
    </div>
  );
}

export function EngineSettings({ children }: VariantProps) {
  const on = useEngines((state) => state.on);
  const mark = useRef<HTMLSpanElement>(null);
  const [place, setPlace] = useState<Element | null>(null);
  useLayoutEffect(() => setPlace(mark.current!.closest(".settings")!.querySelector('[data-group="chat"]')), []);
  return (
    <>
      <span ref={mark} hidden />
      {children}
      {place && createPortal(
        <div data-testid="engine-settings">
          <div className="settings-row"><div className="settings-text"><span>Akra 가 일을 맡기는 곳</span><span className="muted">켜진 곳 가운데 그 일을 할 수 있는 곳을 Akra 가 고릅니다. 끄면 새 일을 맡기지 않습니다.</span></div></div>
          {ENGINES.map((each) => (
            <label key={each.id} className="settings-row" data-testid={`engine-${each.id}`}>
              <div className="settings-text"><span>{each.name}</span><span className="muted">{each.hint}</span></div>
              {each.ready ? <input type="checkbox" checked={on.includes(each.id)} onChange={(event) => setEngine(each.id, event.target.checked)} aria-label={each.name} /> : <span className="muted">준비 중</span>}
            </label>
          ))}
          <PlanRow />
        </div>, place)}
    </>
  );
}
