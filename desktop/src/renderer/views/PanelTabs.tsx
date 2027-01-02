// 오른쪽 패널 머리의 탭이다 (plan 48 시안 C). 폭에 들어가는 탭만 보이고 나머지는 "+N" 메뉴에 있다.
import { useLayoutEffect, useRef, useState } from "react";

import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import type { Panel, PanelId } from "../extensions/panelDefinitions";
import { openPanel } from "../session/uiStore";
import { fittingTabs, TAB_GAP_PX } from "./fittingTabs";
import { ToolMenu } from "./ToolMenu";

const face = (item: Panel) => <><Icon name={item.icon} size={14} />{item.label}</>;

export function PanelTabs({ tools, panel }: { tools: readonly Panel[]; panel: PanelId }) {
  const row = useRef<HTMLElement>(null);
  const ruler = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState<{ widths: readonly number[]; more: number; room: number }>({ widths: [], more: 0, room: 0 });
  const ids = tools.map(({ id }) => id).join();
  useLayoutEffect(() => {
    const measure = () => {
      const widths = [...ruler.current!.children].map((item) => item.getBoundingClientRect().width);
      setSize({ more: widths.pop()!, widths, room: row.current!.clientWidth });
    };
    measure();
    // 줄의 폭과 글자의 폭(글꼴, 확대)이 바뀌면 다시 잰다.
    const observer = new ResizeObserver(measure);
    observer.observe(row.current!);
    observer.observe(ruler.current!);
    return () => observer.disconnect();
    // 패널이 바뀌면 옆의 단추(대화로 돌아가기, 최대화)도 바뀐다. 그리기 전에 다시 잰다.
  }, [ids, panel]);
  const selected = tools.findIndex(({ id }) => id === panel);
  // 고른 탭과 "+N" 의 자리이다. 옆의 단추 때문에 이 자리가 없으면 머리가 두 줄이 된다 (`.panel-tabs`).
  const minWidth = size.more + (size.widths[selected] ?? 0) + TAB_GAP_PX;
  const shown = size.widths.length === tools.length
    ? fittingTabs(size.widths, selected, size.room, size.more).map((index) => tools[index]!) : [];
  const rest = tools.filter((item) => !shown.includes(item));
  return (
    <nav ref={row} className="panel-tab-items" style={{ minWidth }} aria-label={t("views.rightPanel")}>
      {shown.map((item) => (
        <button key={item.id} type="button" className={item.id === panel ? "selected" : undefined} aria-pressed={item.id === panel} onClick={() => openPanel(item.id)}>{face(item)}</button>
      ))}
      {rest.length > 0 && <ToolMenu tools={rest} name={t("views.otherPanels")} testId="panel-more" label={<>+{rest.length}<Icon name="chevronDown" size={12} /></>} />}
      {/* 탭의 폭을 재는 보이지 않는 줄이다. 마지막은 "+N" 단추의 폭이다. */}
      <div ref={ruler} className="panel-tab-ruler" aria-hidden="true">
        {tools.map((item) => <span key={item.id}>{face(item)}</span>)}
        <span>+{tools.length}<Icon name="chevronDown" size={12} /></span>
      </div>
    </nav>
  );
}
