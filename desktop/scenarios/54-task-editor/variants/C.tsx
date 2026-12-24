// 시안 C · 창 전체 세 칸: 목록, 편집, 결과가 함께 보인다. 고른 뒤에 옮기거나 지운다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { Empty, SaveBar, TaskDialog, TaskForm, TaskList, TaskResult, useTasks } from "../shared";

export function TaskC(props: VariantProps) {
  const tasks = useTasks(props);
  return <TaskDialog tasks={tasks} className="te-c">
    <div className="te-split">
      <TaskList tasks={tasks} />
      <div className="te-detail">
        {tasks.chosen === undefined ? <Empty /> : <><div className="te-scroll"><TaskForm tasks={tasks} /></div><SaveBar tasks={tasks} /></>}
      </div>
      {tasks.chosen && <div className="te-detail te-third"><div className="te-scroll"><TaskResult tasks={tasks} /></div></div>}
    </div>
  </TaskDialog>;
}
