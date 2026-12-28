// 시안 A · 확인할 것 먼저: 사람을 기다리는 것이 맨 위에 있다. 도는 일과 남은 작업은 한 줄씩이고, 병렬 실행은 아래 막대이다.
import { useState } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { Criteria, criteriaCount, Frame, Leftovers, LookRow, ParallelLine, Section, TaskLine, useAkra, WorkingRows } from "../shared";

export function AkraPanelA({ children }: VariantProps) {
  const akra = useAkra();
  const [open, setOpen] = useState<string | null>(null);
  const waiting = new Set(akra.looks.map((look) => look.taskId));
  const doing = new Set([...akra.working.map((agent) => agent.task_title), ...akra.looks.map((look) => look.title)]);
  const rest = akra.planning?.active_tasks.filter((task) => !waiting.has(task.task_id) && !doing.has(task.title)) ?? [];
  const working = akra.working.length + akra.talks.length + akra.merging.length;
  return <Frame product={children} foot={<ParallelLine akra={akra} />}>
    {akra.looks.length > 0 ? <Section title="확인할 것" count={akra.looks.length}>
      <ul className="fleet-list">{akra.looks.map((look) => {
        const count = look.taskId ? criteriaCount(akra.planning, look.taskId) : null, shown = open === look.key;
        return <LookRow key={look.key} look={count?.failed ? { ...look, text: `완료 기준 ${count.total}개 중 ${count.failed}개 실패` } : look}
          extra={count && <button type="button" aria-expanded={shown} data-testid="akra-criteria" onClick={() => setOpen(shown ? null : look.key)}>{shown ? "기준 닫기" : "기준 보기"}</button>}>
          {shown && look.taskId && <Criteria akra={akra} taskId={look.taskId} />}
        </LookRow>;
      })}</ul>
    </Section> : <p className="ap-calm" data-testid="akra-calm">지금 확인할 것이 없습니다.</p>}
    {working > 0 && <Section title="하는 중" count={working}><WorkingRows akra={akra} /></Section>}
    <Section title={working > 0 || akra.looks.length > 0 ? "다음 작업" : "작업"} count={rest.length}>
      <ul className="ap-rows">{rest.map((task) => <li key={task.task_id}><TaskLine akra={akra} task={task} badge={task.status === "in_progress" ? "진행 중" : undefined} /></li>)}</ul>
      <Leftovers akra={akra} />
    </Section>
  </Frame>;
}
