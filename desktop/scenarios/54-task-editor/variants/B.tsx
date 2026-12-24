// 시안 B · 옆 패널: 창을 띄우지 않는다. 대화를 보면서 고친다. 목록에서 작업으로 들어가고 뒤로 나온다. 고른 뒤에 옮기거나 지운다.
import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { ContentTabs, SaveBar, StatusChip, TaskForm, TaskList, TaskResult, useTasks } from "../shared";

export function TaskB(props: VariantProps) {
  const tasks = useTasks(props);
  const [panel, setPanel] = useState<Element | null>(null);
  useEffect(() => setPanel(document.querySelector(".right-panel")), []);
  const inTask = tasks.chosen !== undefined;
  if (!panel) return null;
  return createPortal(<div data-slot="task-editor" className="te-side" role="region" aria-label="작업" data-testid="te">
    <header className="te-head">
      {inTask && <button type="button" className="button" onClick={() => void tasks.choose(undefined)} data-testid="te-back"><Icon name="chevronLeft" size={13} />작업 목록</button>}
      <h2>{inTask ? (tasks.chosen === null ? "새 작업" : "") : "작업"}</h2>
      {tasks.task && <StatusChip task={tasks.task} />}
      <button type="button" className="icon-button" aria-label="닫기" onClick={() => void tasks.close()} data-testid="te-close"><Icon name="close" size={15} /></button>
    </header>
    {!inTask ? <TaskList tasks={tasks} /> : <div className="te-detail">
      <ContentTabs tasks={tasks} />
      <div className="te-scroll">{tasks.chosen && tasks.tab === "result" ? <TaskResult tasks={tasks} /> : <TaskForm tasks={tasks} />}</div>
      {!(tasks.chosen && tasks.tab === "result") && <SaveBar tasks={tasks} />}
    </div>}
  </div>, panel);
}
