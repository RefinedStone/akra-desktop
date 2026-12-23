// 시안 B · 오른쪽 레일: 창의 오른쪽 끝에 아이콘과 이름이 세로로 늘 있다. 한 번 눌러 열고, 바꾸고, 닫는다. 위 막대에는 변경만 남는다.
// 레일이 본문의 폭 60px 을 쓴다.
import { Fragment } from "react";

import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { togglePanel, useUiStore } from "../../../src/renderer/session/uiStore";
import { GROUPS, toolOf } from "../core";
import { PanelTitle, ReviewActions, ReviewChip, useStagePanel } from "../shared";

export function ToolsB({ stage }: VariantProps) {
  useStagePanel(stage);
  return <ReviewChip />;
}

export function TabsB() {
  return <><span className="c48-title"><PanelTitle /></span><ReviewActions /></>;
}

export function RailB({ children }: VariantProps) {
  const panel = useUiStore((state) => state.panel);
  return <>
    {children}
    <nav className="c48-rail" aria-label="도구" data-testid="c48-rail">
      {GROUPS.map((group, at) => <Fragment key={group.name}>
        {at > 0 && <hr />}
        {group.ids.map((id) => {
          const tool = toolOf(id)!;
          return <button key={id} type="button" aria-pressed={panel === id} title={panel === id ? `${tool.label} 닫기` : tool.label} onClick={() => togglePanel(id)}><Icon name={tool.icon} size={16} />{tool.label}</button>;
        })}
      </Fragment>)}
    </nav>
  </>;
}
