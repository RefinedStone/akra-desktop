// 시안 A · 이름 메뉴: 패널 머리에는 지금 패널의 이름만 있다. 이름을 누르면 묶은 목록이 나온다. 위 막대의 "도구" 도 같은 목록이다.
// 탭 줄이 없으므로 패널이 몇 개여도 넘치지 않는다.
import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { PanelTitle, Pop, ReviewActions, ReviewChip, ToolList, ToolsButton, useStagePanel } from "../shared";

export function ToolsA({ stage }: VariantProps) {
  useStagePanel(stage);
  return <><ReviewChip /><ToolsButton /></>;
}

export function TabsA({ stage }: VariantProps) {
  return <>
    <Pop testId="c48-name" title="다른 패널로 바꾸기" className="c48-title" side="start" startOpen={stage === "switch"}
      label={<><PanelTitle /><Icon name="chevronDown" size={12} /></>}>
      {(close) => <ToolList close={close} />}
    </Pop>
    <ReviewActions />
  </>;
}
