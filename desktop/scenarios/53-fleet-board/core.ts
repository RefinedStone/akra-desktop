// plan 53 의 값 층이다 (plan 44 §5.2): 저장소 넷에 흩어진 할 일과 진행 중인 대화이다. 새 core 칸은 없다. 이 파일은 화면
// 코드(`*.tsx`)를 읽지 않는다: node 의 시험도 이 파일을 읽는다.
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";
import { KERNEL_PROTOCOL_VERSION, type AttachResponse, type AttentionCause, type AttentionItem, type AttentionSubjectKind } from "../../src/shared/kernel-protocol/generated";
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";
import type { Turn } from "../../src/shared/protocol/generated/v2/Turn";

export const REPOS = ["/work/shop-web", "/work/shop-api", "/work/design-tokens", "/work/docs-site"] as const;
export const WORKSPACE = REPOS[0];
/** `partial` 단계에서 커널이 답하지 않는 저장소이다. */
const SILENT = REPOS[1];
const MINUTE = 60_000;
/** 화면의 "몇 분 전" 이 자연스럽도록 연 때를 기준으로 잡는다. */
const now = Date.now();

/** 커널의 확인 항목 하나이다. id 와 판의 모양은 커널과 같다 (`attention.rs`). 커널은 PR 검증의 시각을 주지 않는다: `minutes` 가 null 이다. */
export interface Demand { repo: string; item: AttentionItem }
function demand(repo: string, cause: AttentionCause, kind: AttentionSubjectKind, id: string, revision: string, summary: string, minutes: number | null): Demand {
  const updated_at = minutes === null ? null : new Date(now - minutes * MINUTE).toISOString();
  return { repo, item: { id: `${kind}:${id}:${revision}`, revision, cause, subject: { kind, id }, summary, updated_at, next: [{ step: "ask_user" }] } };
}

const DEMANDS: Demand[] = [
  demand(REPOS[1], "task_awaiting_user", "task", "task_reserve", "4", "재고가 모자라면 예약 주문을 받습니까?", 26),
  demand(REPOS[2], "issue_decision_pending", "issue_decision", "decision_contrast", "1", "이슈 #31 어두운 화면의 대비를 어디까지 올릴지", 75),
  demand(REPOS[0], "turn_failed", "thread", "thr_index", "turn:turn_index:7", "검색 색인을 더 빠르게 만들기", 41),
  demand(REPOS[1], "pr_validation_failed", "pull_request", "87", "3", "PR #87 재고 잠금: 검사 1개 실패 (integration)", null),
  demand(REPOS[0], "pr_creation_offered", "pull_request", "example/shop-web#218", "1", "PR #218 장바구니 합계의 반올림 고치기", 8),
  demand(REPOS[1], "task_proposed", "task", "task_retry", "2", "재고 알림의 재시도 횟수 줄이기", 190),
];

/** 답을 기다리는 명령이다. 커널의 항목이 아니라 Codex 의 승인 요청이다. */
export const APPROVAL = {
  id: "approval_1", method: "item/commandExecution/requestApproval",
  params: { threadId: "thr_discount", turnId: "turn_discount", itemId: "item_1", command: "npm run migrate:discounts -- --dry-run", cwd: WORKSPACE, reason: "실제로 바꾸기 전에 바뀔 줄을 먼저 봅니다." },
};

/** 실패한 턴의 기록이다. "실패한 까닭 보기" 를 누르면 제품이 이것을 읽는다. */
const FAILED: Turn = {
  id: "turn_index", rootTurnId: null, itemsView: "full", status: "failed", error: { message: "사용 한도에 닿아 턴이 멈췄습니다.", codexErrorInfo: null, additionalDetails: null, misalignment: null },
  startedAt: Math.floor(now / 1000) - 3600, completedAt: Math.floor(now / 1000) - 2460, durationMs: 1_140_000,
  items: [{ type: "agentMessage", id: "item_a", text: "색인을 나누고 시간을 재는 중이었습니다. 바뀐 파일은 search_index.ts 하나입니다.", phase: null, moderation: null, memoryCitation: null, delivery: null, questions: null }],
};

export const demandsAt = (stage: string): Demand[] => (stage === "calm" ? [] : DEMANDS);

const T0 = Math.floor(now / 1000);
const thread = (id: string, cwd: string, name: string, minutes: number, active = false): Thread => ({
  id, sessionId: `ses_${id}`, forkedFromId: null, parentThreadId: null, preview: name, ephemeral: false, section: null, sectionEnteredAt: null,
  projectId: null, historyMode: "paginated", modelProvider: "openai", model: "gpt-6-luna", reasoningEffort: null, createdAt: T0 - 90_000,
  updatedAt: T0 - minutes * 60, recencyAt: null, status: active ? { type: "active", activeFlags: [] } : { type: "idle" }, path: null, cwd,
  cliVersion: "0.0.0", originator: null, source: "appServer", threadSource: null, agentNickname: null, agentRole: null, gitInfo: null, name, turns: [],
});
const THREADS: Thread[] = [
  thread("thr_discount", REPOS[0], "할인 표를 새 형식으로 옮기기", 3),
  thread("thr_sort", REPOS[0], "검색 결과의 정렬 바꾸기", 2, true),
  thread("thr_index", REPOS[0], "검색 색인을 더 빠르게 만들기", 41),
  thread("thr_stock", REPOS[1], "재고 잠금 고치기", 200),
  thread("thr_button", REPOS[2], "버튼 색 이름 정리", 130),
  thread("thr_install", REPOS[3], "설치 안내 번역", 6, true),
  thread("thr_links", REPOS[3], "끊어진 링크 찾기", 1500),
];
// 눌러 본 결과이다. 페이지를 다시 열면 처음으로 돌아간다.
let attached: string = WORKSPACE;
const started = new Set<string>([WORKSPACE]);
let offerDecided = false;

export function answer(method: string, params: unknown, stage: string): GatewayAnswer | undefined {
  const items = (repo: string) => demandsAt(stage).map((each) => each.repo === repo ? each.item : null)
    .filter((item): item is AttentionItem => item !== null && !(offerDecided && item.cause === "pr_creation_offered"));
  if (method === "thread/list") return { result: { data: THREADS, nextCursor: null, backwardsCursor: null } };
  if (method === "thread/read") return { result: { thread: THREADS.find((each) => each.id === (params as { threadId: string }).threadId) } };
  if (method === "thread/turns/list") return { result: { data: [FAILED], nextCursor: null, backwardsCursor: null } };
  if (method === "akra/kernel/attach") {
    attached = (params as { workspace: string }).workspace;
    started.add(attached);
    return { result: { client_id: "scenario-client", kernel: `kernel-${attached}`, protocol_version: KERNEL_PROTOCOL_VERSION } satisfies AttachResponse };
  }
  if (method === "akra/kernel/fleet_attention") {
    const { workspace } = params as { workspace: string };
    if (stage === "partial" && workspace === SILENT && !started.has(workspace)) return { error: { code: -32013, message: "커널이 없습니다." } };
    return { result: { kernel: `kernel-${workspace}`, items: items(workspace) } };
  }
  if (method === "akra/kernel/query" && (params as { query?: { type?: string } }).query?.type === "attention") {
    return { result: { type: "attention", items: items(attached) } };
  }
  if (method === "akra/kernel/command") {
    const { command } = params as { command: { type: string; repository?: string; number?: number; decision?: string } };
    if (command.type !== "decide_pr_creation_offer") return undefined;
    offerDecided = true;
    return { result: { processed: true, result: { type: "pr_creation_offer_decided", repository: command.repository, number: command.number, changed: true, revision: 2, resolution: command.decision === "register" ? "registered" : "ignored" } } };
  }
  return undefined;
}
