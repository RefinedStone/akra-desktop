// 시안 C · 옆 패널: 목표가 오른쪽 패널을 쓴다. 단계가 세로로 모두 보이고, 지금 할 일은 패널 아래에 늘 같은 자리에 있다.
import { useState } from "react";
import { create } from "zustand";

import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { useUiStore } from "../../../src/renderer/session/uiStore";
import { currentOf, Decision, Details, GoalMenu, needsPerson, Progress, RunActions, State, Steps, useGoal, useQuietStart } from "../shared";

const useSide = create<{ open: boolean }>(() => ({ open: true }));

/** 옆 패널을 닫았거나 다른 패널을 열었을 때만 대화 위에 한 줄이 있다. */
export function GoalLineC() {
  useQuietStart();
  const goal = useGoal();
  const { open } = useSide();
  const other = useUiStore((state) => state.panel !== null);
  if (!goal || (open && !other)) return null;
  return <section className="c51 c51-top" data-testid="c51-line"><header className="c51-bar">
    <State goal={goal} />
    <span className="c51-title">{needsPerson(goal) ? goal.goal : `${currentOf(goal)?.id} · ${currentOf(goal)?.title}`}</span>
    <Progress goal={goal} />
    <button type="button" className="button" data-testid="c51-open" onClick={() => { useUiStore.setState({ panel: null }); useSide.setState({ open: true }); }}>목표 열기</button>
  </header></section>;
}

export function GoalSideC({ goTo, children }: VariantProps) {
  const goal = useGoal();
  const { open } = useSide();
  const other = useUiStore((state) => state.panel !== null);
  const [width] = useState(400);
  if (other || !open || !goal) return <>{children}</>;
  const asks = needsPerson(goal);
  return <aside className="right-panel c51 c51-side" style={{ width }} data-testid="c51-c">
    <header className="c51-bar">
      <Icon name="stack" size={14} /><b>목표</b><State goal={goal} />
      <span className="c51-end"><GoalMenu goal={goal} />
        <button type="button" className="icon-button" title="패널 닫기" aria-label="패널 닫기" onClick={() => useSide.setState({ open: false })}><Icon name="close" /></button></span>
    </header>
    <div className="c51-scroll">
      <h3>{goal.goal}</h3>
      <p className="muted">{goal.host} <Progress goal={goal} /></p>
      <Steps goal={goal} />
      <Details goal={goal} steps={false} />
    </div>
    <footer className="c51-foot">
      {asks ? <Decision key={goal.phase} goal={goal} goTo={goTo} plan={false} /> : <div className="c51-actions"><RunActions /></div>}
    </footer>
  </aside>;
}
