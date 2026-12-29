// 설정 창의 "대화와 AI" 묶음에 줄 네 개를 더한다. 창과 줄의 모양은 제품의 것이다 (`views/SettingsDialog.tsx`).
import { useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { ENGINES, setEngine, useEngines } from "../engines";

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
          <div className="settings-row"><div className="settings-text"><span>Akra 가 일을 맡기는 곳</span><span className="muted">위에서부터 먼저 맡깁니다. 끄면 새 일을 맡기지 않습니다.</span></div></div>
          {ENGINES.map((each) => (
            <label key={each.id} className="settings-row" data-testid={`engine-${each.id}`}>
              <div className="settings-text"><span>{each.name}</span><span className="muted">{each.hint}</span></div>
              {each.ready ? <input type="checkbox" checked={on.includes(each.id)} onChange={(event) => setEngine(each.id, event.target.checked)} aria-label={each.name} /> : <span className="muted">준비 중</span>}
            </label>
          ))}
        </div>, place)}
    </>
  );
}
