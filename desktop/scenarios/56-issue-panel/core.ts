// plan 56 의 값 층이다 (plan 44 §5.2): 이슈를 수집하고 자율 수준이 "제안" 인 저장소 하나이다. 새 core 칸은 없다.
// 이 파일은 화면 코드(`*.tsx`)를 읽지 않는다: node 의 시험도 이 파일을 읽는다.
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";
import type { IssueActionState, IssueControlState, IssueDecisionHistoryState, IssueDecisionRequestState, IssueEventReference, IssueListGroup, IssueListItem, IssueTriageState, KernelQueryAnswer } from "../../src/shared/kernel-protocol/generated";
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";
import type { Turn } from "../../src/shared/protocol/generated/v2/Turn";

export const WORKSPACE = "/work/shop-api";
export const REPLY = "재고 확인과 차감을 한 트랜잭션으로 묶으면 됩니다.";
const T0 = Date.UTC(2026, 11, 24, 3, 0, 0);
const at = (minutes: number) => new Date(T0 - minutes * 60_000).toISOString();
const REVISION = 41;
const binding = { id: "binding-shop-api", provider: "github", server_id: "github.com", repository_id: "R_shop_api", project_scope: { workspace_dir: WORKSPACE } } as const;
const reference = (number: number): IssueEventReference => ({ provider: "github", server_id: binding.server_id, repository_id: binding.repository_id, issue_id: `I_${number}`, project_scope: binding.project_scope });
const HASH = { version: 1, sha256: "7a41".padEnd(64, "0") };

const BODY = `## 현상
같은 상품을 두 사람이 동시에 주문하면 재고가 -1 이 된다. 2026-12-23 에 세 번 있었다.

## 다시 만드는 방법
1. 재고가 1 인 상품을 고른다.
2. 두 창에서 동시에 주문한다.
3. 두 주문이 모두 성공하고 재고가 -1 로 보인다.

## 원인 후보
- \`order::place\` 가 재고를 읽은 뒤 차감하기 전에 다른 주문이 들어온다.
- 예약 재고를 푸는 작업이 같은 줄을 다시 쓴다.

## 완료 기준
- 동시에 온 주문 두 개 중 하나만 성공한다.
- 재고가 0 보다 작아지지 않는다.
- 실패한 주문은 "재고가 없습니다" 를 돌려준다.`;

const triage = (number: number): IssueTriageState => ({
  revision: 6, policy_version: "policy-7", observation_revision: 12, tracked_revision: 3, field_hash: HASH, stale: false,
  basis: { version: 1, issue: reference(number), source: "shared", disclosure_policy_version: "disclosure-2", validation_policy_version: "validation-3", requirements_sha256: "1".repeat(64), evidence_sha256: "2".repeat(64), pinned_source_commit: null },
  eligibility: "eligible", readiness: "ready", risk_class: "normal", effective_mode: "propose",
  reasons: [{ code: "execution_grant_required", summary: "자율 수준이 제안이라서 사람이 시작을 승인해야 합니다.", next: [], next_summary: "완료 기준을 확인한 뒤 작업 시작을 승인하거나 보류하세요." }],
  gates: [{ gate: "start", action: "human", enabled: true, gate_revision: 2 }, { gate: "delivery", action: "human", enabled: true, gate_revision: 2 }, { gate: "merge", action: "human", enabled: true, gate_revision: 2 }],
  observation: { assumed_mode: "auto", disposition: "human_approval", observation_only: false },
});

const item = (number: number, title: string, code: IssueListItem["presentation"]["status"]["code"], label: string, summary: string): IssueListItem => ({
  issue: reference(number), binding_id: binding.id, tracked: { state: code, held: false, stale: false, unknown: false } as IssueListItem["tracked"], triage: triage(number),
  current: {
    status: "observed", remote_state: "open", labels: { completeness: "complete", items: [] }, assignees: { completeness: "complete", items: [] }, author: null,
    label_actors: { completeness: "complete", items: [] }, linked_pull_request: "absent",
    content: { kind: "shared", policy_version: "disclosure-2", basis: { field_hash: HASH, provider_updated_at: at(95) }, shared_copy: { title, body: BODY } },
  },
  presentation: { number, title, url: `https://github.com/example/shop-api/issues/${number}`, status: { code, label }, reason: { code: "workflow", summary } },
});

const DECIDE = item(231, "재고가 음수가 되는 주문이 있다", "awaiting_decision", "결정 대기", "작업을 시작하기 전에 사용자의 결정을 기다립니다.");
const RUNNING = item(228, "주문 취소가 재고를 두 번 되돌린다", "running", "실행 중", "작업자가 구현을 검증하고 있습니다.");
const ITEMS = [
  DECIDE,
  item(224, "재고 부족 안내에 남은 수량을 보인다", "awaiting_decision", "결정 대기", "작업자의 질문에 답변이 필요합니다."),
  RUNNING,
  item(219, "주문 목록의 두 번째 쪽이 비어 있다", "in_review", "리뷰 중", "PR 검사가 끝나기를 기다립니다."),
  item(233, "환불 금액이 1원 다르다", "ready", "준비됨", "시작할 자리를 기다립니다."),
  item(217, "배송 메모에 줄바꿈이 사라진다", "needs_info", "정보 필요", "완료 기준이 없어 작성자의 답을 기다립니다."),
  item(212, "관리자 화면의 날짜가 하루 이르다", "discovered", "발견됨", "이슈를 수집했습니다."),
];
const GROUPS = [
  { id: "awaiting_decision", label: "결정이 필요한 이슈", item_indices: [0, 1] },
  { id: "running", label: "진행 중", item_indices: [2, 3] },
  { id: "ready", label: "준비됨", item_indices: [4] },
  { id: "discovered", label: "더 볼 이슈", item_indices: [5, 6] },
] as unknown as IssueListGroup[];

const decision = (id: string, question: string, issue: IssueEventReference): IssueDecisionRequestState => ({
  id, kind: "start_approval", subject: { kind: "issue", issue }, gate: "start", state: "open", revision: 1,
  basis: { policy_version: "policy-7", gate_revision: 2, authorization_epoch: 4, field_hash: HASH, work_order_id: "wo-231" }, question,
  options: [
    { id: "approve", label: "작업 시작", effect: "완료 기준 3개로 작업을 만들고 작업자에게 맡깁니다." },
    { id: "hold", label: "보류", effect: "작업을 시작하지 않고 이슈를 보류합니다." },
    { id: "revise", label: "사양 다시 확인", effect: "작성자에게 완료 기준을 다시 묻습니다." },
  ],
  recommended: "approve", on_timeout: "wait", due_at: at(-26 * 60),
});
const OPEN = decision("decision-start", "완료 기준 3개를 확인했습니다. 이 이슈의 작업을 시작할까요?", DECIDE.issue);
const past = (id: string, issue: IssueEventReference, state: "answered" | "superseded", summary: string): IssueDecisionHistoryState => {
  const request = { ...decision(id, "이 이슈의 작업을 시작할까요?", issue), state, due_at: null };
  return { request, resolution_reason: { code: state === "answered" ? "answered" : "basis_changed", summary },
    decision: { decision_id: id, kind: request.kind, subject: request.subject, gate: request.gate, basis: request.basis, state, ...(state === "answered" ? { answer_by: "human", option: "approve" } : {}) } };
};

const CONTROL: IssueControlState = { tracked: true, held: false, taken_over: false, cancelled: false, authorization_epoch: 4 };
const actions = (running: boolean): IssueActionState[] => (["hold_issue", "release_issue", "steer_issue", "take_over_issue", "retriage_issue", "cancel_issue_work", "track_issue", "untrack_issue"] as const).map((command) => {
  const reason = command === "release_issue" ? "보류 중이 아닙니다." : command === "track_issue" ? "이미 추적 중입니다."
    : !running && command === "steer_issue" ? "아직 시작한 작업이 없습니다." : !running && command === "cancel_issue_work" ? "취소할 작업이 없습니다." : null;
  return { command, enabled: reason === null, reason };
});

const TIMELINE = [
  [74, "이슈를 수집했습니다."], [61, "이슈를 판정했습니다: 준비됨."], [52, "사용자가 작업 시작을 승인했습니다."], [48, "작업자가 구현을 시작했습니다."],
  [26, "작업자가 구현을 끝냈습니다."], [11, "검증 1회째가 실패했습니다: 예약 재고 시험 1개."], [4, "검증 2회째를 시작했습니다."],
] as const;

function detail(running: boolean): KernelQueryAnswer {
  return {
    type: "issue", status: "ready", revision: REVISION, as_of_unix_ms: T0, item: running ? RUNNING : DECIDE,
    open_decisions: running ? [] : [OPEN],
    decision_history: running
      ? [past("decision-start-228", RUNNING.issue, "answered", "사용자의 답변을 기록했습니다."), past("decision-start-227", RUNNING.issue, "superseded", "이슈 본문이 바뀌어 이전 결정을 종료했습니다.")]
      : [past("decision-start-230", DECIDE.issue, "superseded", "이슈 본문이 바뀌어 이전 결정을 종료했습니다.")],
    comment_requests: running ? [{ comment_id: "IC_4821", author_id: "example-dev", kind: "retriage", status: "expired" }] : [],
    control: CONTROL, actions: actions(running),
    conversation: running ? { kind: "thread", thread_id: THREAD.id } : { kind: "draft", shared_copy: { title: DECIDE.presentation.title!, body: BODY } },
    ...(running ? {
      execution: { status: "ready", work_order_id: "wo-228", revision: 9, state: "running", state_label: "실행 중 · 검증", execution_attempts: 1, execution_attempt_limit: 3, verification_attempts: 2,
        review_pull_request_url: null, terminal_class: null, recovery: null },
      feedback: { revision: 2, publication_attempts: 1, external_state: "open" },
      timeline: { status: "ready", has_older: false, entries: TIMELINE.map(([minutes, summary], index) => ({ sequence: 90 + index, kind: "issue_execution_progressed", recorded_at: at(minutes), summary })) },
    } : {}),
  } as KernelQueryAnswer;
}

const TURN: Turn = {
  id: "turn_1", rootTurnId: null, itemsView: "full", status: "completed", error: null, startedAt: T0 / 1000 - 300, completedAt: T0 / 1000 - 240, durationMs: 60_000,
  items: [
    { type: "userMessage", id: "item_u", clientId: null, content: [{ type: "text", text: "재고가 음수가 되지 않게 하려면?", text_elements: [] }] },
    { type: "agentMessage", id: "item_a", text: REPLY, phase: null, moderation: null, memoryCitation: null, delivery: null, questions: null },
  ],
};
const THREAD: Thread = {
  id: "thr_negative", sessionId: "ses_negative", forkedFromId: null, parentThreadId: null, preview: "음수 재고", ephemeral: false, section: null, sectionEnteredAt: null,
  projectId: null, historyMode: "paginated", modelProvider: "openai", model: "gpt-6-luna", reasoningEffort: null, createdAt: T0 / 1000 - 300, updatedAt: T0 / 1000 - 240, recencyAt: null,
  status: { type: "idle" }, path: null, cwd: WORKSPACE, cliVersion: "0.0.0", originator: null, source: "appServer", threadSource: null, agentNickname: null, agentRole: null,
  gitInfo: null, name: "재고가 음수가 되는 주문", turns: [],
};

/** `list` 는 목록, `decide` 는 결정이 필요한 이슈, `progress` 는 실행 중인 이슈, `settings` 는 자동화 설정이다. */
export function answer(method: string, params: unknown, stage: string): GatewayAnswer | undefined {
  if (method === "thread/list") return { result: { data: [THREAD], nextCursor: null, backwardsCursor: null } };
  if (method === "thread/resume" || method === "thread/read") return { result: { thread: THREAD, model: THREAD.model, modelProvider: "openai", serviceTier: null, cwd: WORKSPACE } };
  if (method === "thread/turns/list") return { result: { data: [TURN], nextCursor: null, backwardsCursor: null } };
  if (method !== "akra/kernel/query") return undefined;
  const { query } = params as { query: { type: string } };
  // 캡처는 첫 줄을 누른다. 실행 중인 이슈를 볼 때는 그 묶음을 앞에 둔다.
  const groups = stage === "progress" ? [GROUPS[1]!, GROUPS[0]!, ...GROUPS.slice(2)] : GROUPS;
  const answers: Record<string, () => unknown> = {
    issues: () => ({ type: "issues", status: "ready", revision: REVISION, items: ITEMS, groups, next_after: null }),
    issue: () => detail(stage === "progress"),
    issue_automation: () => ({
      type: "issue_automation", status: "ready", mode: "observe", epoch: 3, revision: REVISION, binding_id: binding.id, binding, collecting: false, consecutive_failures: 0,
      last_attempt_at_ms: T0 - 5 * 60_000, last_success_at_ms: T0 - 5 * 60_000, last_failure: null, next_poll_after_ms: null,
      binding_pause: { status: "ready", binding_id: binding.id, revision: 2, paused: false, pending: null },
      autonomy: { status: "ready", requested_level: "propose", effective_level: "propose", cap: "gated", revision: REVISION, policy_version: "policy-7", pending: false,
        choices: ["off", "observe", "propose", "gated", "auto"].map((level) => ({ level, enabled: level !== "auto", requires_confirmation: level === "gated", reason: level === "auto" ? "프로젝트 정책의 상한을 넘습니다." : null })) },
    }),
    issue_automation_policy: () => ({
      type: "issue_automation_policy", status: "ready", workspace: WORKSPACE, version: "policy-7",
      files: [{ scope: "project", label: "프로젝트 정책", path: `${WORKSPACE}/.akra/issue-automation.toml`, status: "readable", open_target: "project" }],
      settings: [{ key: "budget.max_parallel", label: "동시 실행 상한", value: "2", origins: [{ scope: "project", label: "프로젝트 정책" }], resolution: "minimum", resolution_summary: "사용자와 프로젝트의 상한 중 작은 값입니다." }],
    }),
    thread_activity: () => ({ type: "thread_activity", threads: [] }),
  };
  const found = answers[query.type]?.();
  return found ? { result: found } : undefined;
}
