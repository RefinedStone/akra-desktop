// 시안 A · 목록과 편집: 같은 자리의 창이다. 왼쪽에서 작업을 고르고 오른쪽에서 고친다. 결과는 탭이다. 고른 뒤에 옮기거나 지운다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { ContentTabs, Empty, SaveBar, TaskDialog, TaskForm, TaskList, TaskResult, useTasks } from "../shared";

export function TaskA(props: VariantProps) {
  const tasks = useTasks(props);
  return <TaskDialog tasks={tasks} className="te-a">
    <div className="te-split">
      <TaskList tasks={tasks} />
      <div className="te-detail">
        {tasks.chosen === undefined ? <Empty /> : <>
          <ContentTabs tasks={tasks} />
          <div className="te-scroll">{tasks.chosen && tasks.tab === "result" ? <TaskResult tasks={tasks} /> : <TaskForm tasks={tasks} />}</div>
          {!(tasks.chosen && tasks.tab === "result") && <SaveBar tasks={tasks} />}
        </>}
      </div>
    </div>
  </TaskDialog>;
}
