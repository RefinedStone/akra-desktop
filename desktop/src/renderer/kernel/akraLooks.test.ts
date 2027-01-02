import { describe, expect, it } from "vitest";

import type { AttentionItem, ParallelAgent, ParallelPrValidation, PlanningTask, ThreadActivity } from "../../shared/kernel-protocol/generated";
import { akraWork } from "./akraLooks";
import type { KernelView } from "./kernelConnection";

const item = (cause: AttentionItem["cause"], kind: AttentionItem["subject"]["kind"], id: string, summary = id): AttentionItem => ({ id: `${kind}:${id}:1`, revision: "1", cause, subject: { kind, id }, summary, next: [] });
const task = (task_id: string): PlanningTask => ({ rank: 1, task_id, title: `제목 ${task_id}`, status: "ready", priority: 1, direction_title: "d" });
const agent = (slot: number, state: ParallelAgent["state"], rest: Partial<ParallelAgent> = {}): ParallelAgent =>
  ({ agent_id: `a${slot}`, slot_id: `s${slot}`, branch: `b${slot}`, task_title: `일 ${slot}`, state, duration: "1분", summary: "요약", ...rest });
const talk = (thread_id: string, approval?: string): ThreadActivity =>
  ({ thread_id, running: true, active_turn_id: null, auto_follow_active: false, ...(approval ? { approval: { approval_id: "p", server_request_id: "1", summary: approval, details: [] } } : {}) });
const validation = (state: ParallelPrValidation["state"]): ParallelPrValidation => ({ pull_request_number: 7, url: "https://example.invalid/pull/7", state, phase: "pre_merge_observation", reason: "검사 대기" });

function work({ items = [], failed = false, threads = [], agents = [], tasks = [], skipped = [], pr, pause }: {
  items?: AttentionItem[] | null; failed?: boolean; threads?: ThreadActivity[]; agents?: ParallelAgent[]; tasks?: PlanningTask[];
  skipped?: { task_id: string; title: string; status: "awaiting_user" | "blocked"; reason: string }[]; pr?: ParallelPrValidation; pause?: string;
}) {
  const kernel = {
    attentionItems: items, attentionFailed: failed, threads,
    parallel: { enabled: true, supervisor: { agents, merge_queue: [], ...(pr ? { pr_validation: pr } : {}) } },
    planning: { status: "ready_with_task", active_tasks: tasks, proposed_tasks: [], skipped_tasks: skipped, auto_follow_pause_reason: pause },
  } as unknown as KernelView;
  return akraWork(kernel, (id) => id === "t1" ? "대화 하나" : undefined);
}

describe("akraWork", () => {
  it("승인이 먼저이고, 확인 항목과 대화의 사건이 같은 승인을 말하면 한 줄이다", () => {
    const { looks, talks } = work({ items: [item("task_awaiting_user", "task", "x"), item("approval_pending", "thread", "t1", "npm test")], threads: [talk("t1", "npm test"), talk("t2")] });
    expect(looks.map(({ title, text, action }) => [title, text, action])).toEqual([["대화 하나", "승인 대기: npm test", "대화 열기"], ["x", "작업이 답을 기다립니다", "답하기"]]);
    expect(talks.map((each) => each.thread_id)).toEqual(["t2"]);
  });

  it("확인 항목을 읽지 못해도 승인과 막힌 PR 과 멈춘 작업자는 보인다", () => {
    const { known, looks } = work({ items: null, failed: true, threads: [talk("t1", "npm test")], agents: [agent(1, "failed")], pr: { ...validation("blocked"), blocker: "리뷰 의견 1개" } });
    expect(known).toBe("failed");
    expect(looks.map((look) => look.source)).toEqual(["thread", "pull_request", "worker"]);
    expect(looks[1]).toMatchObject({ title: "PR #7", target: { kind: "url", url: "https://example.invalid/pull/7" } });
    expect(work({ items: null }).known).toBe("reading");
  });

  it("작업은 확인할 것, 하는 중, 다음 작업 가운데 한 곳에만 있다", () => {
    const result = work({ items: [item("criteria_not_met", "task", "x")], agents: [agent(1, "running", { task_id: "y" }), agent(2, "failed", { task_id: "z", thread_id: "t9" })],
      tasks: ["w", "x", "y", "z"].map(task), skipped: [{ task_id: "s", title: "s", status: "blocked", reason: "r" }] });
    expect(result.looks.map((look) => look.taskId)).toEqual(["x", "z"]);
    expect(result.workers.map((each) => each.taskId)).toEqual(["y"]);
    expect(result.tasks.map((each) => each.task_id)).toEqual(["w"]);
    expect(result.skipped).toHaveLength(1);
  });

  it("작업자에 작업의 id 가 없으면 제목으로 짐작하지 않고 둘 다 보인다", () => {
    const result = work({ agents: [agent(1, "running", { task_title: "제목 y" })], tasks: [task("y")] });
    expect([result.workers.length, result.tasks.length]).toEqual([1, 1]);
  });

  it("답을 기다리는 작업은 제외된 작업에 다시 나오지 않는다", () => {
    const skipped = [{ task_id: "x", title: "x", status: "awaiting_user" as const, reason: "r" }];
    expect(work({ items: [item("task_awaiting_user", "task", "x")], skipped }).skipped).toEqual([]);
    expect(work({ items: null, failed: true, skipped }).skipped).toHaveLength(1);
  });

  it("같은 작업의 기준은 한 줄에서만 펼치고, 멈춘 작업자의 턴 실패는 다시 적지 않는다", () => {
    const { looks } = work({ items: [item("criteria_not_met", "task", "z"), item("turn_failed", "thread", "t9")], agents: [agent(2, "failed", { task_id: "z", thread_id: "t9" })] });
    expect(looks.map(({ source, taskId }) => [source, taskId])).toEqual([["task", "z"], ["worker", undefined]]);
  });

  it("승인을 기다리는 작업자의 작업은 승인 줄이 이어받고, 답하면 돌아온다", () => {
    const agents = [agent(1, "running", { task_id: "x", thread_id: "t1" })], tasks = [task("x")];
    const before = work({ agents, tasks, threads: [talk("t1")] }), waiting = work({ agents, tasks, threads: [talk("t1", "npm test")] });
    expect([before.looks.length, before.workers.map((each) => each.taskId), before.tasks.length]).toEqual([0, ["x"], 0]);
    expect([waiting.looks.map((look) => look.taskId), waiting.workers.length, waiting.tasks.length]).toEqual([["x"], 0, 0]);
  });

  it("작업의 이름은 커널의 요약이 아니라 작업에서 찾고, 모르면 id 를 적는다", () => {
    const stuck = (id: string) => item("criteria_not_met", "task", id, "Delivery is waiting for unmet criteria.");
    const { looks } = work({ items: ["x", "y", "z"].map(stuck), tasks: [task("x")], agents: [agent(1, "running", { task_id: "y" })] });
    expect(looks.map((look) => look.title)).toEqual(["제목 x", "일 1", "z"]);
  });

  it("도는 작업자의 작업에 확인할 것이 있으면 기준은 확인할 것에서만 펼친다", () => {
    const agents = [agent(1, "running", { task_id: "x", thread_id: "t1" })];
    const running = work({ items: [item("criteria_not_met", "task", "x")], agents });
    expect([running.looks[0]?.taskId, running.workers[0]?.taskId]).toEqual(["x", undefined]);
    const asking = work({ items: [item("criteria_not_met", "task", "x")], agents, threads: [talk("t1", "npm test")] });
    expect(asking.looks.map(({ source, taskId }) => [source, taskId])).toEqual([["thread", undefined], ["task", "x"]]);
  });

  it("상태를 모르거나 복구가 필요한 작업자는 확인할 것이고, 정리 중인 작업자는 아니다", () => {
    const result = work({ agents: [agent(1, "unknown"), agent(2, "official_refresh_recovery_needed"), agent(3, "cleanup_pending")] });
    expect(result.looks.map((look) => look.title)).toEqual(["일 1", "일 2"]);
    expect(result.workers.map((each) => each.agent.agent_id)).toEqual(["a3"]);
  });

  it("제안은 넣지 않고, PR 등록 제안은 그 자리에서 정한다", () => {
    const { looks } = work({ items: [item("task_proposed", "task", "x"), item("pr_creation_offered", "pull_request", "9")] });
    expect(looks).toHaveLength(1);
    expect(looks[0]).toMatchObject({ target: null, offer: { cause: "pr_creation_offered" } });
  });

  it("저장소의 문제는 이유를 같이 적고, 진행 중인 PR 검증은 하는 중에 있다", () => {
    const { looks, validation: running } = work({ items: [item("auto_follow_paused", "repository", "r", "planning paused")], pause: "사용량이 끝났습니다", pr: validation("remediation") });
    expect(looks[0]).toMatchObject({ title: "자동 진행이 멈췄습니다. 이어서 할지 정하세요", text: "사용량이 끝났습니다", target: { kind: "tasks" } });
    expect(running?.pull_request_number).toBe(7);
  });

  it("갈 곳이 없는 작업자에는 단추가 없다", () => {
    expect(work({ agents: [agent(1, "failed")] }).looks[0]?.target).toBeNull();
    expect(work({ agents: [agent(1, "failed", { task_id: "x" })] }).looks[0]).toMatchObject({ action: "작업 열기", target: { kind: "task", id: "x" } });
  });
});
