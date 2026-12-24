// plan 53 의 값 층이다 (plan 44 §5.2): 저장소 넷에 흩어진 할 일과 진행 중인 대화이다. 새 core 칸은 없다. 이 파일은 화면
// 코드(`*.tsx`)를 읽지 않는다: node 의 시험도 이 파일을 읽는다.
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";
import type { AttentionCause, AttentionItem, AttentionSubjectKind } from "../../src/shared/kernel-protocol/generated";
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";

export const REPOS = ["/work/shop-web", "/work/shop-api", "/work/design-tokens", "/work/docs-site"] as const;
export const WORKSPACE = REPOS[0];
/** `partial` 단계에서 커널이 답하지 않는 저장소이다. */
const SILENT = REPOS[1];
const MINUTE = 60_000;
/** 화면의 "몇 분 전" 이 자연스럽도록 연 때를 기준으로 잡는다. */
const now = Date.now();

/** 할 일 하나이다. `item` 은 커널이 지금 주는 값이고, `command` 와 `failure` 는 제품이 이미 읽는 승인 요청과 실패 기록이다. */
export interface Demand {
  repo: string;
  item: AttentionItem;
  command?: { text: string; reason: string };
  failure?: { error: string; answer: string };
}

/** 커널은 승인과 PR 검증의 시각을 주지 않는다. 그래서 `minutes` 가 null 이면 화면에도 시각이 없다. */
function demand(repo: string, cause: AttentionCause, kind: AttentionSubjectKind, id: string, summary: string, minutes: number | null, extra: Partial<Demand> = {}): Demand {
  const updated_at = minutes === null ? null : new Date(now - minutes * MINUTE).toISOString();
  return { repo, item: { id: `${kind}:${id}`, revision: "1", cause, subject: { kind, id }, summary, updated_at, next: [{ step: "ask_user" }] }, ...extra };
}

const DEMANDS: Demand[] = [
  demand(REPOS[0], "approval_pending", "thread", "thr_discount", "할인 표를 새 형식으로 옮기기", null,
    { command: { text: "npm run migrate:discounts -- --dry-run", reason: "실제로 바꾸기 전에 바뀔 줄을 먼저 봅니다." } }),
  demand(REPOS[0], "task_awaiting_user", "task", "task_coupon", "정액 쿠폰과 정률 쿠폰이 함께 있으면 무엇을 먼저 계산합니까?", 26),
  demand(REPOS[0], "pr_creation_offered", "pull_request", "218", "PR #218 장바구니 합계의 반올림 고치기", 8),
  demand(REPOS[1], "turn_failed", "thread", "thr_stock", "재고 조회 속도 개선", 41,
    { failure: { error: "사용 한도에 닿아 턴이 멈췄습니다.", answer: "색인을 더하고 조회 시간을 재는 중이었습니다. 바뀐 파일은 stock_query.rs 하나입니다." } }),
  demand(REPOS[1], "pr_validation_failed", "pull_request", "87", "PR #87 재고 잠금: 검사 1개 실패 (integration)", null),
  demand(REPOS[1], "task_proposed", "task", "task_retry", "재고 알림의 재시도 횟수 줄이기", 190),
  demand(REPOS[2], "issue_decision_pending", "issue_decision", "31", "이슈 #31 어두운 화면의 대비를 어디까지 올릴지", 75),
];

export function demandsAt(stage: string): Demand[] {
  if (stage === "calm") return [];
  if (stage === "partial") return DEMANDS.filter((each) => each.repo !== SILENT);
  return DEMANDS;
}
export const silentAt = (stage: string): readonly string[] => (stage === "partial" ? [SILENT] : []);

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
  thread("thr_stock", REPOS[1], "재고 조회 속도 개선", 41),
  thread("thr_button", REPOS[2], "버튼 색 이름 정리", 130),
  thread("thr_install", REPOS[3], "설치 안내 번역", 6, true),
  thread("thr_links", REPOS[3], "끊어진 링크 찾기", 1500),
];
/** 끝났지만 아직 읽지 않은 대화이다. 제품은 이 값을 창의 상태(`unreadThreadIds`)에 둔다. */
const UNREAD: readonly string[] = ["thr_button"];
export interface Follow { id: string; repo: string; title: string; updatedAt: number; unread: boolean }
/** 내가 할 일이 없는 대화 중 작업 중인 것과 읽을 것이다. 그 밖의 대화는 사이드바에만 있다. */
export function followsAt(stage: string): Follow[] {
  const mine = new Set(demandsAt(stage).map((each) => each.item.subject.id));
  return THREADS.filter((each) => !mine.has(each.id) && (each.status.type === "active" || UNREAD.includes(each.id)))
    .map((each) => ({ id: each.id, repo: each.cwd, title: each.name ?? each.preview, updatedAt: each.updatedAt, unread: UNREAD.includes(each.id) }));
}

let attached: string = WORKSPACE;
export function answer(method: string, params: unknown, stage: string): GatewayAnswer | undefined {
  const items = (repo: string) => demandsAt(stage).filter((each) => each.repo === repo).map((each) => each.item);
  if (method === "thread/list") return { result: { data: THREADS, nextCursor: null, backwardsCursor: null } };
  if (method === "akra/kernel/attach") {
    attached = (params as { workspace: string }).workspace;
    return undefined;
  }
  if (method === "akra/kernel/fleet_attention") {
    const { workspace } = params as { workspace: string };
    if (silentAt(stage).includes(workspace)) return { error: { code: -32013, message: "커널이 없습니다." } };
    return { result: { kernel: `kernel-${workspace}`, items: items(workspace) } };
  }
  if (method === "akra/kernel/query" && (params as { query?: { type?: string } }).query?.type === "attention") {
    return { result: { type: "attention", items: items(attached) } };
  }
  return undefined;
}
