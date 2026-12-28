// 시안 C · 작업 카드: 작업마다 기준, 작업자, 막힌 것이 한 카드에 있다. 작업에 묶이지 않은 것은 아래에 따로 있다.
import { useState } from "react";

import { TASK_STATUS_LABEL } from "../../../src/renderer/kernel/taskList";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { Criteria, criteriaCount, Frame, Leftovers, LookRow, LookState, openThread, ParallelLine, Section, TaskLine, useAkra, WorkingRows } from "../shared";

export function AkraPanelC({ children }: VariantProps) {
  const akra = useAkra();
  const [open, setOpen] = useState<string | null>(null);
  const tasks = [...(akra.planning?.skipped_tasks.filter((task) => task.status === "awaiting_user") ?? []), ...(akra.planning?.active_tasks ?? [])];
  // 시안에서는 제목으로 잇는다. 제품은 워커가 하는 작업의 id 가 있어야 한다 (core 범위).
  const lookOf = (id: string, title: string) => akra.looks.find((look) => look.taskId === id || look.title === title);
  const loose = akra.looks.filter((look) => !tasks.some((task) => lookOf(task.task_id, task.title) === look));
  const cards = [...tasks].sort((a, b) => Number(Boolean(lookOf(b.task_id, b.title))) - Number(Boolean(lookOf(a.task_id, a.title))));
  const agents = akra.working.filter((agent) => !tasks.some((task) => task.title === agent.task_title)), others = agents.length + akra.talks.length + akra.merging.length;
  return <Frame product={children} foot={<ParallelLine akra={akra} />}>
    {akra.known !== "known" && <LookState akra={akra} />}
    <Section title="작업" count={tasks.length}>{cards.map((task) => {
      const look = lookOf(task.task_id, task.title), worker = akra.working.find((agent) => agent.task_title === task.title);
      const shown = open === task.task_id, count = criteriaCount(akra, task.task_id);
      return <article key={task.task_id} className="ap-card" data-look={Boolean(look)} data-testid="akra-card">
        <div className="ap-card-head"><TaskLine akra={akra} task={task} badge={TASK_STATUS_LABEL[task.status]} /></div>
        {look && <div className="ap-card-line" data-bad={look.bad}><span>{look.text}</span>
          {count && <button type="button" aria-expanded={shown} onClick={() => setOpen(shown ? null : task.task_id)}>{shown ? "기준 닫기" : "기준 보기"}</button>}
          <button type="button" onClick={look.open}>{look.action}</button></div>}
        {worker && <div className="ap-card-line"><span className="muted">작업자 · {worker.summary} · {worker.duration}</span>
          {worker.thread_id && <button type="button" onClick={() => openThread(worker.thread_id!)}>대화 열기</button>}</div>}
        {shown && <Criteria akra={akra} taskId={task.task_id} />}
      </article>;
    })}<Leftovers akra={akra} /></Section>
    {loose.length > 0 && <Section title="작업 밖의 확인할 것" count={loose.length}><ul className="fleet-list">{loose.map((look) => <LookRow key={look.key} look={look} />)}</ul></Section>}
    {others > 0 && <Section title="작업 밖의 하는 중" count={others}><WorkingRows akra={akra} agents={agents} /></Section>}
  </Frame>;
}
