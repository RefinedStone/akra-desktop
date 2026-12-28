// 시안 B · 탭 셋: 확인할 것, 작업, 실행을 나누어 하나씩 본다.
import { useState } from "react";

import { TASK_STATUS_LABEL } from "../../../src/renderer/kernel/taskList";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { Criteria, Frame, Leftovers, LookRow, LookState, ParallelLine, Section, TaskLine, useAkra, WorkingRows } from "../shared";

type Tab = "look" | "tasks" | "run";

export function AkraPanelB({ children }: VariantProps) {
  const akra = useAkra();
  const [picked, setTab] = useState<Tab | null>(null);
  const tab = picked ?? (akra.looks.length > 0 || akra.known !== "known" ? "look" : "tasks");
  const tasks = akra.planning?.active_tasks ?? [], running = akra.working.length + akra.talks.length + akra.merging.length;
  const names: [Tab, string][] = [["look", akra.known === "known" ? `확인할 것 ${akra.looks.length}` : "확인할 것"], ["tasks", `작업 ${tasks.length}`], ["run", `실행 ${running}`]];
  return <Frame product={children}>
    <div className="segmented" role="group" aria-label="Akra 의 내용">{names.map(([id, label]) =>
      <button key={id} type="button" className={tab === id ? "selected" : undefined} aria-pressed={tab === id} onClick={() => setTab(id)}>{label}</button>)}</div>
    {tab === "look" && <>{akra.looks.length > 0 && <ul className="fleet-list">{akra.looks.map((look) => <LookRow key={look.key} look={look} />)}</ul>}<LookState akra={akra} /></>}
    {tab === "tasks" && <><ul className="ap-rows">{tasks.map((task) => <li key={task.task_id}>
      <TaskLine akra={akra} task={task} badge={TASK_STATUS_LABEL[task.status]} />
      {akra.planning?.task_evidence?.tasks.some((each) => each.scope.task_id === task.task_id) && <details className="ap-note"><summary>완료 기준</summary><Criteria akra={akra} taskId={task.task_id} /></details>}
    </li>)}</ul><Leftovers akra={akra} /></>}
    {tab === "run" && <>
      <Section title="병렬 실행"><ParallelLine akra={akra} /></Section>
      {running > 0 && <Section title="하는 중" count={running}><WorkingRows akra={akra} /></Section>}
    </>}
  </Frame>;
}
