// plan 61 의 값 층이다 (plan 44 §5.2): 병렬 실행을 켠 저장소 하나이다. 작업자와 작업은 `task_id` 로 잇는다.
// 이 파일은 화면 코드(`*.tsx`)를 읽지 않는다: node 의 시험도 이 파일을 읽는다.
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";
import type {
  AttentionCause, AttentionItem, AttentionSubjectKind, KernelQueryAnswer, ParallelAgent, PlanningCriterionEvidenceState, PlanningTask, PlanningTaskStatus, TaskEvidenceTaskState,
} from "../../src/shared/kernel-protocol/generated";
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";
import type { Turn } from "../../src/shared/protocol/generated/v2/Turn";

export const WORKSPACE = "/work/shop-api";
export const REPLY = "재고 확인과 차감을 한 트랜잭션으로 묶었습니다.";
const now = Date.now(), T0 = Math.floor(now / 1000);
const at = (minutes: number) => new Date(now - minutes * 60_000).toISOString();

const thread = (id: string, name: string, minutes: number, active = false): Thread => ({
  id, sessionId: `ses_${id}`, forkedFromId: null, parentThreadId: null, preview: name, ephemeral: false, section: null, sectionEnteredAt: null,
  projectId: null, historyMode: "paginated", modelProvider: "openai", model: "gpt-6-luna", reasoningEffort: null, createdAt: T0 - 90_000,
  updatedAt: T0 - minutes * 60, recencyAt: null, status: active ? { type: "active", activeFlags: [] } : { type: "idle" }, path: null, cwd: WORKSPACE,
  cliVersion: "0.0.0", originator: null, source: "appServer", threadSource: null, agentNickname: null, agentRole: null, gitInfo: null, name, turns: [],
});
const THREADS = [
  thread("thr_stock", "재고가 음수가 되는 주문", 2),
  thread("thr_migrate", "예약 재고 표를 옮기기", 4),
  thread("thr_page", "주문 목록의 두 번째 쪽", 6),
  thread("thr_notice", "품절 안내에 남은 수량", 18),
];
const TURN: Turn = {
  id: "turn_1", rootTurnId: null, itemsView: "full", status: "completed", error: null, startedAt: T0 - 300, completedAt: T0 - 240, durationMs: 60_000,
  items: [
    { type: "userMessage", id: "item_u", clientId: null, content: [{ type: "text", text: "재고가 음수가 되지 않게 고쳐 줘.", text_elements: [] }] },
    { type: "agentMessage", id: "item_a", text: REPLY, phase: null, moderation: null, memoryCitation: null, delivery: null, questions: null },
  ],
};

const criterion = (id: string, scenario: string, channel: PlanningCriterionEvidenceState["criterion"]["channel"], rest: Partial<PlanningCriterionEvidenceState> = {}): PlanningCriterionEvidenceState =>
  ({ criterion: { id, scenario, channel, essential: true, ...(channel === "command" ? { verification_recipe: "git_diff_check_v1" as const } : {}) }, state: "pending", ...rest });
const TREE = { head_commit_sha: "4b".repeat(20), tree_sha: "6d".repeat(20), worktree_clean: true };
const evidence = (task_id: string, criteria: PlanningCriterionEvidenceState[]): TaskEvidenceTaskState =>
  ({ scope: { task_id, scope_id: "8c".repeat(32), acceptance_revision: 2, criteria_sha256: "3f".repeat(32) }, source: { kind: "running_lease", tree: TREE }, criteria });
/** Akra 가 직접 확인한 결과이다. 앱은 모양이 틀린 증거를 버리므로 모든 칸을 채운다. */
const verified = (task_id: string, criterion_id: string, exit_code: number, minutes: number): PlanningCriterionEvidenceState["host_verification"] => {
  const attempt = { attempt_id: "1a".repeat(32), scope: evidence(task_id, []).scope, criterion_id, recipe: "git_diff_check_v1" as const, attempt: 1, requested_at: at(minutes) };
  const stream = { sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", size_bytes: 0, complete: true };
  return { attempt, phase: "finished", state: exit_code === 0 ? "passed" : "failed", receipt: { event_id: `task-verification-finished:${attempt.attempt_id}`, evidence_revision: 4, verification: {
    attempt, artifact: { sha256: "2b".repeat(32), size_bytes: 512 }, finished_at: at(minutes),
    manifest: { recipe: "git_diff_check_v1", base_commit_sha: "7f".repeat(20), base_tree_sha: "8e".repeat(20), source: TREE, git_binary_sha256: "3c".repeat(32),
      command_sha256: "4d".repeat(32), environment_sha256: "5e".repeat(32), configuration_sha256: "6f".repeat(32) },
    result: { kind: "executed", observation: { outcome: { kind: "exited", exit_code }, started_at: at(minutes), finished_at: at(minutes), duration_ms: 50, stdout: stream, stderr: stream } },
  } } };
};
const report = (task_id: string, id: string, status: "pass" | "fail", minutes: number): PlanningCriterionEvidenceState["evidence"] => ({
  event_id: `criterion-evidence:${id}`, evidence_revision: 4,
  evidence: {
    scope: evidence(task_id, []).scope, criterion_id: id, attempt_id: "5e".repeat(32), attempt: 1, status, artifact: { sha256: "9a".repeat(32), size_bytes: 1_842 },
    recorded_tree: TREE, by: "worker-1", recorded_at: at(minutes),
  },
});
const CRITERIA = {
  lock: evidence("task_lock", [
    criterion("one-wins", "동시에 온 주문 두 개 중 하나만 성공한다.", "command", { state: "fail", evidence: report("task_lock", "one-wins", "fail", 9), host_verification: verified("task_lock", "one-wins", 2, 9) }),
    criterion("never-negative", "재고가 0 보다 작아지지 않는다.", "command", { state: "pass", evidence: report("task_lock", "never-negative", "pass", 9), host_verification: verified("task_lock", "never-negative", 0, 9) }),
    criterion("message", "실패한 주문은 \"재고가 없습니다\" 를 돌려준다.", "http"),
  ]),
  page: evidence("task_page", [criterion("second-page", "두 번째 쪽에 주문 20개가 보인다.", "http"), criterion("empty-page", "마지막 쪽 뒤에는 빈 목록이 온다.", "http")]),
  refund: evidence("task_refund", [criterion("rounding", "환불 금액이 결제 금액과 같다.", "command")]),
};

const task = (rank: number, task_id: string, title: string, status: PlanningTaskStatus): PlanningTask => ({ rank, task_id, title, status, priority: 20, direction_title: "재고" });
const TASKS = {
  lock: task(1, "task_lock", "재고를 한 트랜잭션에서 차감한다", "in_progress"),
  page: task(2, "task_page", "주문 목록의 두 번째 쪽을 고친다", "in_progress"),
  notice: task(3, "task_notice", "품절 안내에 남은 수량을 보인다", "in_progress"),
  refund: task(4, "task_refund", "환불 금액의 1원 차이를 없앤다", "ready"),
  memo: task(5, "task_memo", "배송 메모의 줄바꿈을 남긴다", "ready"),
};

const agent = (slot: number, thread_id: string, task_id: string, task_title: string, state: ParallelAgent["state"], duration: string, summary: string): ParallelAgent =>
  ({ agent_id: `agent-${slot}`, slot_id: `slot-${slot}`, branch: `akra/${thread_id.slice(4)}`, thread_id, task_id, task_title, state, duration, summary });
const RUNNING = [
  agent(1, "thr_page", TASKS.page.task_id, TASKS.page.title, "running", "6분", "쪽 번호의 시작을 0 에서 1 로 고치는 중"),
  agent(2, "thr_migrate", "task_migrate", "예약 재고 표를 옮긴다", "running", "4분", "옮기기 전에 바뀔 줄을 확인하는 중"),
];
const FAILED = agent(3, "thr_notice", TASKS.notice.task_id, TASKS.notice.title, "failed", "18분", "시험 2개가 실패해서 멈췄습니다.");

/** 답을 기다리는 작업은 `active_tasks` 가 아니라 `skipped_tasks` 에서 온다 (`attention.rs`). */
const RESERVE = "모자라면 예약 주문을 받는다", RETRY = "재고 알림의 재시도를 줄인다";
const attention = (cause: AttentionCause, kind: AttentionSubjectKind, id: string, summary: string, minutes: number | null): AttentionItem =>
  ({ id: `${kind}:${id}:1`, revision: "1", cause, subject: { kind, id }, summary, updated_at: minutes === null ? null : at(minutes), next: [{ step: "ask_user" }] });
const ATTENTION = [
  attention("approval_pending", "thread", "thr_migrate", "npm run migrate:reserve -- --dry-run", 4),
  attention("task_awaiting_user", "task", "task_reserve", RESERVE, null),
  attention("criteria_not_met", "task", "task_lock", "Delivery is waiting for unmet criteria.", 9),
  attention("task_proposed", "task", "task_retry", RETRY, null),
  attention("pr_validation_blocked", "pull_request", "87", "리뷰 의견 1개가 남았습니다.", null),
];

// 눌러 본 결과이다. 페이지를 다시 열면 처음으로 돌아간다.
let enabled: boolean | null = null;

/** `busy` 는 확인할 것이 다섯, `calm` 은 일만 도는 때, `unknown` 은 확인할 것을 읽지 못한 때, `off` 는 병렬 실행을 끄고 일도 없는 때이다. */
export function answer(method: string, params: unknown, stage: string): GatewayAnswer | undefined {
  const busy = stage === "busy", off = stage === "off";
  if (method === "thread/list") return { result: { data: THREADS, nextCursor: null, backwardsCursor: null } };
  if (method === "thread/resume" || method === "thread/read") {
    const found = THREADS.find(({ id }) => id === (params as { threadId: string }).threadId) ?? THREADS[0]!;
    return { result: { thread: found, model: found.model, modelProvider: "openai", serviceTier: null, cwd: WORKSPACE } };
  }
  if (method === "thread/turns/list") return { result: { data: [TURN], nextCursor: null, backwardsCursor: null } };
  if (method === "akra/kernel/command") {
    const { command } = params as { command: { type: string } };
    if (command.type !== "enable_parallel" && command.type !== "disable_parallel" && command.type !== "refresh_planning") return undefined;
    if (command.type !== "refresh_planning") enabled = command.type === "enable_parallel";
    return { result: { processed: true } };
  }
  if (method !== "akra/kernel/query") return undefined;
  const { query } = params as { query: { type: string } };
  if (stage === "unknown" && query.type === "attention") return { error: { code: -32000, message: "확인 항목을 읽지 못했습니다." } };
  const on = enabled ?? !off;
  const active = off ? [TASKS.refund, TASKS.memo].map((each, index) => ({ ...each, rank: index + 1 }))
    : busy ? Object.values(TASKS) : [TASKS.lock, TASKS.page, TASKS.refund, TASKS.memo].map((each, index) => ({ ...each, rank: index + 1 }));
  const agents = busy ? [...RUNNING, FAILED] : RUNNING;
  const lock = busy ? CRITERIA.lock : { ...CRITERIA.lock, criteria: [criterion("one-wins", CRITERIA.lock.criteria[0]!.criterion.scenario, "command"), ...CRITERIA.lock.criteria.slice(1)] };
  const answers: Record<string, () => KernelQueryAnswer> = {
    attention: () => ({ type: "attention", items: busy ? ATTENTION : [] }),
    thread_activity: () => ({ type: "thread_activity", threads: off ? [] : [
      { thread_id: "thr_stock", running: true, active_turn_id: "turn_9", auto_follow_active: true },
      { thread_id: "thr_migrate", running: true, active_turn_id: "turn_8", auto_follow_active: false,
        ...(busy ? { approval: { approval_id: "approval_1", server_request_id: "7", summary: "npm run migrate:reserve -- --dry-run", details: [] } } : {}) },
      { thread_id: "thr_page", running: true, active_turn_id: "turn_7", auto_follow_active: false },
    ] }),
    auto_follow: () => ({ type: "auto_follow", max_turns: 3, paused: false }),
    planning: () => ({ type: "planning", status: "ready_with_task", revision: 12, active_tasks: active,
      proposed_tasks: busy ? [task(6, "task_retry", RETRY, "proposed")] : [],
      skipped_tasks: off ? [] : [...(busy ? [{ task_id: "task_reserve", title: RESERVE, status: "awaiting_user" as const, reason: "사용자의 답을 기다립니다." }] : []), { task_id: "task_pay", title: "결제 모듈을 바꾼다", status: "blocked", reason: "앞의 작업이 끝나지 않았습니다." }],
      task_evidence: { planning_revision: 12, evidence_revision: 4, truncated: false, tasks: [lock, CRITERIA.page, CRITERIA.refund] } }),
    list_tasks: () => ({ type: "list_tasks", available: true, planning_revision: 12, tasks: [...active, ...(busy ? [task(0, "task_reserve", RESERVE, "awaiting_user"), task(0, "task_retry", RETRY, "proposed")] : [])].map((each) => ({
      task_id: each.task_id, acceptance_revision: 2, updated_at: at(30), fields: { title: each.title, description: "", status: each.status, direction_id: "direction-1", acceptance: [] } })) }),
    parallel: () => !on ? { type: "parallel", enabled: false } : { type: "parallel", enabled: true, supervisor: {
      state: "supervise",
      pool: { configured: 3, idle: busy ? 0 : 1, leased: busy ? 3 : 2, running: 2, awaiting_cleanup: 0, blocked: busy ? 1 : 0, missing: 0, unavailable: 0, exhausted: false },
      agents: off ? [] : agents, merge_head: "", merge_queue: off ? [] : [{ task_title: "쿠폰 할인의 반올림을 고친다", state: "pr_pending", branch: "akra/coupon", commit: "7c1d9e2" }],
      ...(busy ? { pr_validation: { pull_request_number: 87, phase: "blocked" as const, state: "blocked" as const, url: "https://github.com/example/shop-api/pull/87", reason: "리뷰 의견 1개가 남았습니다.", blocker: "리뷰 의견 1개가 남았습니다." } } : {}),
    } },
  };
  const found = answers[query.type]?.();
  return found ? { result: found } : undefined;
}
