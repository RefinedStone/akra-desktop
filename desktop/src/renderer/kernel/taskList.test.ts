import { expect, it } from "vitest";

import type { PlanningCriterionEvidenceState, PlanningTaskDetails, PlanningTaskStatus, TaskCriterionEvidenceState } from "../../shared/kernel-protocol/generated";
import { criterionOutcome, startRefusal, startsByHand, taskRows, taskStartText, taskStatusChoices, taskStatusNote } from "./taskList";

const task = (task_id: string, title: string, status: PlanningTaskStatus | undefined, minute = 0): PlanningTaskDetails =>
  ({ task_id, acceptance_revision: 1, updated_at: `2026-12-24T00:${String(minute).padStart(2, "0")}:00Z`, fields: { title, status } });
const tasks = [task("t-1", "대기 중인 일", "ready"), task("t-2", "끝난 일", "done"), task("t-3", "답할 일", undefined, 1), task("t-4", "새로 답할 일", "awaiting_user", 5), task("t-5", "취소한 일", "cancelled")];
const ids = (rows: PlanningTaskDetails[]) => rows.map((row) => row.task_id);

it("사용자의 답이 필요한 작업이 먼저이고, 같은 상태에서는 새것이 먼저이다", () => {
  expect(ids(taskRows(tasks, "", false))).toEqual(["t-4", "t-3", "t-1"]);
  expect(ids(taskRows(tasks, " ", true))).toEqual(["t-2", "t-5"]);
});

it("끝난 작업과 진행 중인 작업의 상태는 고를 수 없고, 막힌 작업과 제안은 실행 대기로 바꿀 수 있다", () => {
  expect(taskStatusChoices(null)).toEqual(["awaiting_user", "ready"]);
  for (const fixed of ["done", "cancelled", "in_progress"] as const) expect(taskStatusChoices(fixed)).toEqual([fixed]);
  for (const held of ["proposed", "blocked"] as const) expect(taskStatusChoices(held)).toEqual([held, "awaiting_user", "ready", "done", "cancelled"]);
  expect((["awaiting_user", "proposed", "blocked", "ready", "in_progress", "done", "cancelled"] as const).filter(startsByHand)).toEqual(["awaiting_user", "proposed", "blocked"]);
  expect(taskStatusNote("done", "ready")).toContain("다시 열 수 없습니다");
  expect(taskStatusNote("done", "done")).toContain("바꿀 수 없습니다");
  expect(taskStatusNote("awaiting_user", null)).not.toContain("이슈 패널");
  for (const next of ["awaiting_user", "ready", "done", "cancelled"] as const) expect(taskStatusNote(next, "awaiting_user")).toContain("이슈 패널");
});

it("찾기는 끝난 작업까지 제목과 작업 ID 로 찾는다", () => {
  expect(ids(taskRows(tasks, "일", false))).toHaveLength(5);
  expect(ids(taskRows(tasks, "T-2", false))).toEqual(["t-2"]);
  expect(taskRows(tasks, "없음", false)).toEqual([]);
});

const entry = (state: TaskCriterionEvidenceState | null, host?: Record<string, unknown>): PlanningCriterionEvidenceState => ({
  criterion: { id: "c", scenario: "된다", channel: "command", essential: true, verification_recipe: host ? "git_diff_check_v1" : null }, state, host_verification: host,
} as PlanningCriterionEvidenceState);

it("작업자의 통과 보고는 확인이 아니고, Akra 의 확인과 다르면 나쁜 쪽을 따른다", () => {
  expect(criterionOutcome(entry("pass"))).toEqual({ tone: "reported", label: "작업자 보고: 통과" });
  expect(criterionOutcome(entry("pass", { state: "passed" }))).toEqual({ tone: "confirmed", label: "Akra 가 확인 · 작업자 보고: 통과" });
  expect(criterionOutcome(entry("pass", { state: "failed" }))).toEqual({ tone: "failed", label: "Akra 의 확인 실패 · 작업자 보고: 통과" });
  expect(criterionOutcome(entry("fail", { state: "passed" })).tone).toBe("failed");
  expect(criterionOutcome(entry("pending", { state: "passed", unavailable: "stale" }))).toEqual({ tone: "waiting", label: "Akra 의 확인 대기" });
  expect(criterionOutcome(entry("human_passed", { state: "failed" })).tone).toBe("confirmed");
  expect(criterionOutcome(entry("waived")).tone).toBe("waived");
  expect(criterionOutcome(entry("pending")).label).toBe("아직 확인 안 함");
  expect(criterionOutcome(entry(null))).toEqual({ tone: "waiting", label: "확인할 수 없음" });
});

it("does not start a task that a worker holds or that is no longer open", () => {
  const read = (status: PlanningTaskStatus, runs: string[] = [], runtime_available = true) => startRefusal({
    status: "available", runtime_available, task: { task_id: "t", fields: { title: "t", status }, acceptance_revision: 1, updated_at: "" } as unknown as PlanningTaskDetails,
    sessions: runs.map((completion_state) => ({ completion_state })) as never,
  });
  expect(read("awaiting_user")).toBeNull();
  expect(read("blocked", ["cleaned", "failed", "aborted"])).toBeNull();
  expect(read("awaiting_user", ["cleaned", "awaiting_user"])).toContain("작업자가 이 작업을 가지고 있습니다");
  expect(read("ready")).toContain("실행 대기");
  expect(read("awaiting_user", [], false)).toContain("확인하지 못했습니다");
});

it("puts a task in the draft of a new conversation without saying the title twice", () => {
  const criterion = (scenario: string) => ({ id: scenario, scenario, channel: "command" as const, essential: true });
  expect(taskStartText({ title: "로그인 고치기", description: "토큰이 끝나면 다시 묻는다.", acceptance: [criterion("시험이 통과한다"), criterion("화면이 뜬다")] }))
    .toBe("로그인 고치기\n\n토큰이 끝나면 다시 묻는다.\n\n완료 기준:\n- 시험이 통과한다\n- 화면이 뜬다");
  expect(taskStartText({ title: "로그인 고치기", description: "로그인 고치기\n자세한 글", acceptance: [] })).toBe("로그인 고치기\n자세한 글");
  expect(taskStartText({ title: "제목만", description: "", acceptance: [] })).toBe("제목만");
});
