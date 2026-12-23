// 시안들이 같이 쓰는 부품이다: 단계의 패널 열기, 묶은 도구 목록, 변경 단추, 검토의 배치 단추. 패널의 내용은 기존 화면이다.
import { Fragment, useEffect, useState, type ReactNode } from "react";

import { Icon } from "../../src/renderer/design/icons";
import type { PanelId } from "../../src/renderer/extensions/panelDefinitions";
import type { VariantProps } from "../../src/renderer/scenario/scenarioBridge";
import { openPanel, togglePanel, useUiStore } from "../../src/renderer/session/uiStore";
import { ADDED, GROUPS, panelAt, REMOVED, toolOf } from "./core";
import "./navigation.css";

/** 단계의 패널을 처음에 한 번 연다. 그 뒤에는 사람이 누른 대로 간다. */
export function useStagePanel(stage: string) {
  useEffect(() => {
    const panel = panelAt(stage);
    if (panel) openPanel(panel);
  }, [stage]);
}

export function Pop({ label, title, testId, className, side, startOpen = false, children }: {
  label: ReactNode; title: string; testId: string; className: string; side: "start" | "end"; startOpen?: boolean;
  children(close: () => void): ReactNode;
}) {
  const [open, setOpen] = useState(startOpen);
  const close = () => setOpen(false);
  return (
    <span className="c48-anchor">
      <button type="button" className={className} title={title} aria-label={title} aria-expanded={open} data-testid={testId} onClick={() => setOpen(!open)}>{label}</button>
      {open && <><div className="backdrop" onClick={close} /><div className={`c48-menu ${side}`} data-testid={`${testId}-list`}>{children(close)}</div></>}
    </span>
  );
}

/** 묶은 도구 목록이다. 위 막대, 패널 머리, 명령 팔레트가 이 목록 하나를 쓴다. */
export function ToolList({ close, only }: { close(): void; only?: readonly PanelId[] }) {
  const panel = useUiStore((state) => state.panel);
  return <>{GROUPS.map((group) => {
    const ids = group.ids.filter((id) => !only || only.includes(id));
    return ids.length > 0 && <Fragment key={group.name}>
      <h4>{group.name}</h4>
      {ids.map((id) => {
        const tool = toolOf(id)!;
        return <button key={id} type="button" aria-pressed={panel === id} onClick={() => { openPanel(id); close(); }}><Icon name={tool.icon} size={14} />{tool.label}</button>;
      })}
    </Fragment>;
  })}</>;
}

export function ReviewChip() {
  const selected = useUiStore((state) => state.panel === "review");
  return (
    <button type="button" className={selected ? "chip-button selected" : "chip-button"} aria-pressed={selected} title="변경" data-testid="c48-review" onClick={() => togglePanel("review")}>
      <Icon name="diff" size={13} /><span className="counts"><span className="count-add">+{ADDED}</span> <span className="count-del">−{REMOVED}</span></span><span className="delivery-chip-label">다음: 검토 0/2</span>
    </button>
  );
}

/** 위 막대의 "도구" 메뉴이다. 지금의 "더보기" 자리이다. */
export function ToolsButton() {
  return <Pop testId="c48-tools" title="도구" className="chip-button" side="end" label={<><Icon name="grid" size={14} />도구</>}>{(close) => <ToolList close={close} />}</Pop>;
}

/** 검토 화면의 배치이다. 지금은 탭보다 앞에 있어서 탭의 자리를 줄인다. */
export function ReviewActions() {
  const review = useUiStore((state) => state.panel === "review" && state.view === "thread");
  const split = useUiStore((state) => state.reviewLayout === "split");
  return (
    <span className="c48-actions">
      {review && <button type="button" className="subtle-button" onClick={() => useUiStore.setState({ reviewLayout: split ? "auto" : "split" })}>{split ? "넓게 보기" : "나란히 보기"}</button>}
    </span>
  );
}

export function PanelTitle() {
  const tool = toolOf(useUiStore((state) => state.panel));
  return tool ? <><Icon name={tool.icon} size={14} />{tool.label}</> : null;
}

/** 지금 화면이다. 비교용이고 고르는 시안이 아니다. */
export function TodayTools({ stage, children }: VariantProps) {
  useStagePanel(stage);
  return <>{children}</>;
}
export function TodayTabs({ children }: VariantProps) {
  return <>{children}</>;
}
