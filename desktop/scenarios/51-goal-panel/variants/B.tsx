// 시안 B · 대화 끝에서 묻기: 대화 위에는 늘 한 줄만 있다. 사람이 정할 것은 대화의 마지막 답 바로 아래에 카드로 온다.
import { useState } from "react";

import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { currentOf, Decision, Details, GoalMenu, needsPerson, Progress, RunActions, State, useGoal, useQuietStart } from "../shared";

export function GoalLineB() {
  useQuietStart();
  const goal = useGoal();
  const [open, setOpen] = useState(false);
  if (!goal) return null;
  const asks = needsPerson(goal);
  return <section className="c51 c51-top" data-testid="c51-b">
    <header className="c51-bar">
      <button type="button" className="c51-name" aria-expanded={open} data-testid="c51-toggle" onClick={() => setOpen(!open)}>
        <Icon name={open ? "chevronDown" : "chevronRight"} size={14} /><State goal={goal} />
        <span className="c51-title">{asks ? goal.goal : `${currentOf(goal)?.id} · ${currentOf(goal)?.title}`}</span>
      </button>
      <Progress goal={goal} />
      {asks ? <button type="button" className="button" data-testid="c51-jump"
        onClick={() => document.querySelector('[data-testid="c51-card"]')?.scrollIntoView({ block: "center" })}>할 일로 가기</button> : <RunActions />}
      <GoalMenu goal={goal} />
    </header>
    {open && <div className="c51-body"><p className="muted c51-goal">목표 · {goal.goal}</p><Details goal={goal} start="steps" /></div>}
  </section>;
}

export function GoalCardB({ goTo }: VariantProps) {
  const goal = useGoal();
  if (!goal || !needsPerson(goal)) return null;
  return <section className="c51 c51-card" data-testid="c51-card"><Decision key={goal.phase} goal={goal} goTo={goTo} /></section>;
}
