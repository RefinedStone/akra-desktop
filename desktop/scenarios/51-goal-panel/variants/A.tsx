// 시안 A · 필요할 때 펼치기: 지금 자리(대화 위)에 그대로 있다. 실행 중에는 한 줄이다. 사람이 정할 것이 있으면 그것만 펼친다.
import { useState } from "react";

import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import type { Goal } from "../../../src/renderer/session/goalControl";
import { currentOf, Decision, Details, GoalMenu, type GoTo, needsPerson, Progress, RunActions, State, useGoal, useQuietStart } from "../shared";

export function GoalA({ goTo }: VariantProps) {
  useQuietStart();
  const goal = useGoal();
  return goal ? <Panel key={goal.phase} goal={goal} goTo={goTo} /> : null;
}

function Panel({ goal, goTo }: { goal: Goal; goTo: GoTo }) {
  const asks = needsPerson(goal);
  const [open, setOpen] = useState(asks);
  return <section className="c51 c51-top" data-testid="c51-a">
    <header className="c51-bar">
      <button type="button" className="c51-name" aria-expanded={open} data-testid="c51-toggle" onClick={() => setOpen(!open)}>
        <Icon name={open ? "chevronDown" : "chevronRight"} size={14} /><State goal={goal} />
        <span className="c51-title">{asks ? goal.goal : `${currentOf(goal)?.id} · ${currentOf(goal)?.title}`}</span>
      </button>
      <Progress goal={goal} />
      {!asks && <RunActions />}
      <GoalMenu goal={goal} />
    </header>
    {open && <div className="c51-body">
      {asks ? <Decision goal={goal} goTo={goTo} /> : <p className="muted c51-goal">목표 · {goal.goal}</p>}
      <Details goal={goal} start={asks ? null : "steps"} steps={goal.phase !== "review"} />
    </div>}
  </section>;
}
