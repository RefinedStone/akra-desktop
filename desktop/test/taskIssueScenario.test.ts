// plan 54 와 55 의 시나리오에서 저장과 만들기가 실제로 상태를 바꾸는지 본다. 시안이 이 답으로 움직인다.
import { expect, it } from "vitest";

import { answer as task, EDIT_TASK } from "../scenarios/54-task-editor/core";
import { answer as issue } from "../scenarios/55-new-issue/core";

const ask = (answer: typeof issue, method: string, params: object, stage = "ready") => (answer(method, params, stage) as { result: never }).result;

it("작업을 저장하면 다음 목록이 바뀌고, 옛 판으로는 저장하지 못한다", () => {
  const list = () => ask(task, "akra/kernel/query", { query: { type: "list_tasks" } }) as { planning_revision: number; tasks: { task_id: string; fields: { title: string } }[] };
  const { planning_revision, tasks } = list();
  const fields = { ...tasks.find((each) => each.task_id === EDIT_TASK)!.fields, title: "고친 제목" };
  const command = { type: "update_task", task_id: EDIT_TASK, task: fields, expected_planning_revision: planning_revision };
  expect(ask(task, "akra/kernel/command", { command })).toMatchObject({ result: { type: "task_updated" } });
  expect(list().tasks.find((each) => each.task_id === EDIT_TASK)!.fields.title).toBe("고친 제목");
  expect(ask(task, "akra/kernel/command", { command })).toMatchObject({ rejection: { reason: "planning_revision_stale" } });
});

it("빈 섹션이 있으면 승인 값을 주지 않고, 가린 비밀값은 공유본에 없다", () => {
  const { title, body } = ask(issue, "akra/issue/create/open", {}, "check") as { title: string; body: string };
  const secret = "shop_live_4f9a21", start = body.indexOf(secret);
  const spans = [{ field: "body", start, end: start + secret.length, class: "secret", decision: null }];
  const preview = (text: string) => ask(issue, "akra/issue/create/preview", { text: { title, body: text, spans } }) as { approval: unknown; preview: { sharedCopy: { body: string }; errors: unknown[] } };
  expect(preview(body)).toMatchObject({ approval: null, preview: { errors: [{ label: "완료 기준", kind: "empty" }] } });
  const ready = preview(`${body}- 하나만 성공한다\n`);
  expect(ready.approval).not.toBeNull();
  expect(ready.preview.sharedCopy.body).not.toContain(secret);
  expect(ask(issue, "akra/issue/create/publish", { text: { title, body: `${body}- 하나만 성공한다\n`, spans } })).toMatchObject({ status: "confirmed", intent: { state: "confirmed" } });
});
