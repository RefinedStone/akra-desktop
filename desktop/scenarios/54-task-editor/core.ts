// plan 54 의 값 층이다 (plan 44 §5.2): 작업 여덟 개가 있는 저장소와 대화 하나이다. 새 core 칸은 없다. 저장하면 이 안에서 실제로
// 바뀐다. 페이지를 다시 열면 처음 값으로 돌아간다. 이 파일은 화면 코드(`*.tsx`)를 읽지 않는다: node 의 시험도 이 파일을 읽는다.
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";
import type {
  CommandResponse, KernelQueryAnswer, PlanningCriterionEvidenceState, PlanningTaskDetails, PlanningTaskStatus,
  TaskAcceptanceCriterion, TaskFields, TaskResultState,
} from "../../src/shared/kernel-protocol/generated";
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";
import type { Turn } from "../../src/shared/protocol/generated/v2/Turn";

export const WORKSPACE = "/work/shop-api";
/** `edit` 단계가 여는 작업과 `result` 단계가 여는 작업이다. 열린 작업과 끝난 작업의 첫 줄이다. */
export const EDIT_TASK = "task-20261224-0031";
const RESULT_TASK = "task-20261223-0018";
export const REPLY = "재고가 모자라면 지금은 주문을 막습니다. 예약 주문을 받으려면 상태 하나를 더해야 합니다.";
const T0 = Date.UTC(2026, 11, 24, 3, 0, 0);
const ago = (minutes: number) => new Date(T0 - minutes * 60_000).toISOString();

const criterion = (id: string, scenario: string, channel: TaskAcceptanceCriterion["channel"], essential = true, recipe: TaskAcceptanceCriterion["verification_recipe"] = null): TaskAcceptanceCriterion =>
  ({ id: `criterion-${id}`, scenario, channel, essential, verification_recipe: recipe });

function task(task_id: string, status: PlanningTaskStatus, title: string, minutes: number, description: string, acceptance: TaskAcceptanceCriterion[] = []): PlanningTaskDetails {
  return { task_id, acceptance_revision: 2, updated_at: ago(minutes), fields: {
    title, description, status, acceptance, direction_id: "dir-stock", base_priority: 20, dynamic_priority_delta: 0, priority_reason: null, depends_on: [], blocked_by: [],
  } };
}

let tasks: PlanningTaskDetails[] = [
  task(EDIT_TASK, "awaiting_user", "재고가 모자라면 예약 주문을 받는다", 26,
    "지금은 재고가 0 이면 주문을 막는다. 예약 상태를 더하고, 재고가 들어오면 먼저 온 주문부터 확정한다.\n예약 주문은 결제하지 않는다.", [
      criterion("a1", "재고가 0 인 상품을 주문하면 상태가 reserved 이다", "command", true, "repo_declared_command_v1"),
      criterion("a2", "재고가 들어오면 먼저 온 예약부터 확정된다", "command"),
      criterion("a3", "주문 화면에 '예약됨' 이 보인다", "screen", false),
    ]),
  task("task-20261224-0033", "in_progress", "재고 잠금을 주문 단위로 나누기", 4, "잠금이 상품 전체를 막는다. 주문 한 건만 막게 한다.", [criterion("b1", "주문 둘이 동시에 들어와도 재고가 음수가 되지 않는다", "command")]),
  task("task-20261224-0029", "ready", "재고 알림의 재시도 횟수 줄이기", 190, "실패한 알림을 10번 다시 보낸다. 3번으로 줄인다.", [criterion("c1", "세 번 실패하면 더 보내지 않는다", "command")]),
  task("task-20261224-0027", "proposed", "창고별 재고 API 나누기", 300, "창고가 둘 이상일 때 응답이 느리다."),
  task("task-20261223-0024", "blocked", "외부 창고 연동", 1500, "외부 계약이 끝나야 시작할 수 있다."),
  task(RESULT_TASK, "done", "재고 부족 오류 글 고치기", 1700, "오류 글에 상품 이름이 없다.", [
    criterion("d1", "오류 글에 상품 이름과 남은 수가 있다", "command", true, "repo_declared_command_v1"),
    criterion("d2", "영어 화면에서도 같은 내용이 보인다", "screen"),
  ]),
  task("task-20261222-0011", "done", "재고 표의 색인 더하기", 3100, "조회가 느리다.", [criterion("e1", "조회 한 번이 50ms 안에 끝난다", "data")]),
  task("task-20261221-0004", "cancelled", "재고를 캐시에 두기", 4600, "색인으로 충분하다."),
];
let planningRevision = 41;
let sequence = 40;

const list = (): KernelQueryAnswer => ({ type: "list_tasks", available: true, planning_revision: planningRevision, tasks });

function result(taskId: string): KernelQueryAnswer | undefined {
  const found = tasks.find((each) => each.task_id === taskId);
  if (!found) return undefined;
  const scope = { task_id: taskId, acceptance_revision: found.acceptance_revision, criteria_sha256: "3f".repeat(32), scope_id: "8c".repeat(32) };
  const done = taskId === RESULT_TASK;
  const criteria = (found.fields.acceptance ?? []).map((each, index): PlanningCriterionEvidenceState => done && index === 0
    ? { criterion: each, state: "pass", host_verification: { phase: "finished", state: "passed" } }
    : { criterion: each, state: "pending", host_verification: each.verification_recipe ? { phase: "pending", state: "pending" } : null });
  const state: TaskResultState = {
    task_id: taskId, task: found, status: "available", planning_revision: planningRevision, runtime_available: true, lineage_available: true, pr_lineage_complete: true,
    dispatch_blocks: [], deliveries: [], work_order: null,
    evidence: { planning_revision: planningRevision, evidence_revision: 6, truncated: false, tasks: [{ scope, criteria }] },
    sessions: done ? [{ session_key: "session-7d1f0c", agent_id: "slot-2", branch: "akra-agent/slot-2/stock-message", state: "completed", completion_state: "completed",
      thread_id: "thr_stock_message", worker_validation_summary: "cargo test stock 14개 통과", delivery_outcome: "merged", updated_at: ago(1710) }] : [],
    pull_requests: done ? [{ record_id: "prv-86-3", number: 86, url: "https://github.com/example/shop-api/pull/86", relation: "source", source_task_id: taskId, state: "terminal", phase: "settled",
      current: true, reason: "검사 6개가 모두 통과했습니다.", next_action: "없음", merge_sha: "5b1e0c9d7a42", integration_method: "squash", integration_evidence_sha: "5b1e0c9d7a42" }] : [],
  };
  return { ...state, type: "task_result" };
}

function save(command: { type: string; task_id?: string; task?: TaskFields; expected_planning_revision?: number }): CommandResponse {
  if (command.type === "create_task" && command.task) {
    const task_id = `task-20261224-00${++sequence}`;
    tasks = [{ task_id, acceptance_revision: 1, updated_at: ago(0), fields: command.task }, ...tasks];
    return { processed: true, result: { type: "task_created", task_id, planning_revision: ++planningRevision } };
  }
  const old = tasks.find((each) => each.task_id === command.task_id);
  if (!old || !command.task || command.expected_planning_revision !== planningRevision) {
    return { processed: true, rejection: { reason: "planning_revision_stale", message: "다른 곳에서 작업을 수정했습니다. 최신 작업을 다시 읽으세요.", next: [] } };
  }
  const next = { ...old, fields: command.task, acceptance_revision: old.acceptance_revision + 1, updated_at: ago(0) };
  tasks = tasks.map((each) => (each === old ? next : each));
  return { processed: true, result: { type: "task_updated", task_id: old.task_id, planning_revision: ++planningRevision } };
}

const TURN: Turn = {
  id: "turn_1", rootTurnId: null, itemsView: "full", status: "completed", error: null, startedAt: T0 / 1000 - 300, completedAt: T0 / 1000 - 240, durationMs: 60_000,
  items: [
    { type: "userMessage", id: "item_u", clientId: null, content: [{ type: "text", text: "재고가 모자랄 때 주문은 어떻게 돼?", text_elements: [] }] },
    { type: "agentMessage", id: "item_a", text: REPLY, phase: null, moderation: null, memoryCitation: null, delivery: null, questions: null },
  ],
};
const THREAD: Thread = {
  id: "thr_stock", sessionId: "ses_stock", forkedFromId: null, parentThreadId: null, preview: "재고와 주문", ephemeral: false, section: null, sectionEnteredAt: null,
  projectId: null, historyMode: "paginated", modelProvider: "openai", model: "gpt-6-luna", reasoningEffort: null, createdAt: T0 / 1000 - 300, updatedAt: T0 / 1000 - 240, recencyAt: null,
  status: { type: "idle" }, path: null, cwd: WORKSPACE, cliVersion: "0.0.0", originator: null, source: "appServer", threadSource: null, agentNickname: null, agentRole: null,
  gitInfo: null, name: "재고가 모자랄 때의 주문", turns: [],
};

export function answer(method: string, params: unknown): GatewayAnswer | undefined {
  if (method === "thread/list") return { result: { data: [THREAD], nextCursor: null, backwardsCursor: null } };
  if (method === "thread/resume" || method === "thread/read") return { result: { thread: THREAD, model: THREAD.model, modelProvider: "openai", serviceTier: null, cwd: WORKSPACE } };
  if (method === "thread/turns/list") return { result: { data: [TURN], nextCursor: null, backwardsCursor: null } };
  if (method === "akra/kernel/command") return { result: save((params as { command: Parameters<typeof save>[0] }).command) };
  if (method !== "akra/kernel/query") return undefined;
  const { query } = params as { query: { type: string; task_id?: string } };
  const brief = (each: PlanningTaskDetails, rank: number) => ({ task_id: each.task_id, title: each.fields.title, status: each.fields.status ?? "ready", priority: 20, rank, direction_title: "재고" });
  const answers: Record<string, () => KernelQueryAnswer | undefined> = {
    list_tasks: list,
    task_result: () => result(query.task_id ?? ""),
    thread_activity: () => ({ type: "thread_activity", threads: [] }),
    auto_follow: () => ({ type: "auto_follow", max_turns: 0, paused: true }),
    parallel: () => ({ type: "parallel", enabled: false }),
    planning: () => ({ type: "planning", status: "ready_with_task", revision: planningRevision, skipped_tasks: [], proposed_tasks: tasks.filter((each) => each.fields.status === "proposed").map(brief),
      active_tasks: tasks.filter((each) => !["done", "cancelled", "proposed"].includes(each.fields.status ?? "")).map(brief) }),
  };
  const found = answers[query.type]?.();
  return found && { result: found };
}
