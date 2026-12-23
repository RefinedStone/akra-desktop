// 시안 C · 들어가는 탭만: 지금처럼 탭이 있다. 폭에 들어가는 수만 보이고 나머지는 "+N" 메뉴에 있다. 지금 패널의 탭은 늘 보인다.
// 메뉴에서 고른 패널은 마지막 탭의 자리에 온다.
import { useEffect, useRef, useState } from "react";

import { Icon } from "../../../src/renderer/design/icons";
import type { PanelId } from "../../../src/renderer/extensions/panelDefinitions";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { openPanel, useUiStore } from "../../../src/renderer/session/uiStore";
import { GROUPS, toolOf } from "../core";
import { Pop, ReviewActions, ReviewChip, ToolList, ToolsButton, useStagePanel } from "../shared";

const ORDER = GROUPS.flatMap((group) => group.ids);
/** 가장 긴 탭과 "+N" 의 폭이다. 제품에서는 실제 폭을 잰다. */
const TAB_WIDTH = 86;
const MORE_WIDTH = 56;

export function ToolsC({ stage }: VariantProps) {
  useStagePanel(stage);
  return <><ReviewChip /><ToolsButton /></>;
}

export function TabsC({ stage }: VariantProps) {
  const panel = useUiStore((state) => state.panel);
  const row = useRef<HTMLElement>(null);
  const [fit, setFit] = useState(3);
  useEffect(() => {
    const element = row.current;
    if (!element) return;
    const observer = new ResizeObserver(() => setFit(Math.max(1, Math.floor((element.clientWidth - MORE_WIDTH) / TAB_WIDTH))));
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  const first: readonly PanelId[] = ORDER.slice(0, fit);
  const shown = !panel || first.includes(panel) ? first : [...first.slice(0, -1), panel];
  const rest = ORDER.filter((id) => !shown.includes(id));
  return <>
    <nav ref={row} className="c48-tabs" aria-label="오른쪽 패널" data-testid="c48-tabs">
      {shown.map((id) => {
        const tool = toolOf(id)!;
        return <button key={id} type="button" data-testid={`c48-tab-${id}`} className={id === panel ? "c48-tab selected" : "c48-tab"} aria-pressed={id === panel} onClick={() => openPanel(id)}><Icon name={tool.icon} size={14} />{tool.label}</button>;
      })}
      {rest.length > 0 && <Pop testId="c48-more" title={`다른 패널 ${rest.length}개`} className="c48-tab" side="end" startOpen={stage === "switch"} label={<>+{rest.length}<Icon name="chevronDown" size={12} /></>}>
        {(close) => <ToolList close={close} only={rest} />}
      </Pop>}
    </nav>
    <span style={{ flex: "none" }}><ReviewActions /></span>
  </>;
}
