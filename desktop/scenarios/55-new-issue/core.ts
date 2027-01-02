// plan 55 의 값 층이다 (plan 44 §5.2): 템플릿이 있는 저장소와 쓰다 만 이슈 하나이다. 새 core 칸은 없다. 만들면 이 안에서 실제로 "생성 확인"
// 이 된다. 페이지를 다시 열면 처음으로 돌아간다. 이 파일은 화면 코드(`*.tsx`)를 읽지 않는다: node 의 시험도 이 파일을 읽는다.
import type { BridgeFixtures, GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";
import type { IssueCreationIntent, IssueCreationOpened, IssueCreationPreview, IssueRepositoryReference } from "../../src/renderer/work/issueCreation";
import type { IssueDraftReadiness, IssueDraftSpan, IssueDraftValidationError } from "../../src/renderer/work/issueDraft";
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";
import type { Turn } from "../../src/shared/protocol/generated/v2/Turn";

export const WORKSPACE = "/work/shop-api";
export const REPOSITORY = "example/shop-api";
export const REPLY = "로그를 보면 재고 확인과 차감 사이에 다른 주문이 들어옵니다.";
const T0 = Date.UTC(2026, 11, 24, 3, 0, 0) / 1000;
const RESULT_URL = "https://github.com/example/shop-api/issues/231";
const reference: IssueRepositoryReference = { provider: "github", serverId: "github.com", repositoryId: "R_shop_api", projectScope: { workspaceDir: WORKSPACE } };

/** 저장소의 템플릿과 정책이 요구하는 섹션이다. */
export const SECTIONS = ["현상", "다시 만드는 방법", "완료 기준"] as const;
const TEMPLATE = "## 현상\n\n\n## 다시 만드는 방법\n\n\n## 완료 기준\n\n";
const TITLE = "재고가 음수가 되는 주문이 있다";
const HALF = `## 현상
같은 상품을 두 사람이 동시에 주문하면 재고가 -1 이 된다. 2026-12-23 에 세 번 있었다.

## 다시 만드는 방법
1. 재고가 1 인 상품을 고른다.
2. 두 창에서 동시에 주문한다. 관리 토큰은 shop_live_4f9a21 이다.

## 완료 기준

`;
const FULL = HALF.replace(" 관리 토큰은 shop_live_4f9a21 이다.", "").replace("## 완료 기준\n\n", "## 완료 기준\n- 동시에 온 주문 두 개 중 하나만 성공한다.\n- 재고가 0 보다 작아지지 않는다.\n");
/** `write` 는 처음 열었을 때, `check` 는 고칠 것이 있을 때, `ready` 는 만들 수 있을 때, `lost` 는 만들기의 답을 잃을 때, `unsure` 는 다시 열었는데 만든 결과를 모를 때이다. */
const draftAt = (stage: string) => (stage === "write" ? { title: "", body: TEMPLATE } : stage === "check" ? { title: TITLE, body: HALF } : { title: TITLE, body: FULL });

/** 내용이 다르면 값이 다르다. 길이만 같은 글을 같은 공유본으로 보지 않는다. */
const digest = (text: string) => [...text].reduce((sum, letter) => Math.imul(sum ^ letter.codePointAt(0)!, 0x01000193) >>> 0, 0x811c9dc5).toString(16).padStart(64, "0");

let sequence = 0;
let intent: IssueCreationIntent | null = null;
function begin(stage: string, predecessorIntentId: string | null = null): IssueCreationIntent {
  const { title, body } = draftAt(stage);
  const unsure = stage === "unsure" && predecessorIntentId === null;
  return { intentId: `create-${++sequence}`, state: unsure ? "needs_confirmation" : "prepared", created: null, sharedCopy: unsure ? { title, body } : null, restoreLinkRequired: false, restoreLinkFinalized: false, predecessorIntentId };
}

function opened(stage: string): IssueCreationOpened {
  intent ??= begin(stage);
  return {
    ...draftAt(stage), repository: reference, intent,
    template: { status: "resolved", path: ".github/ISSUE_TEMPLATE/bug.md", reason: null, requiredInputs: SECTIONS.slice(0, 2).map((label) => ({ label, kind: "section", options: [] })), unsupportedInputs: [] },
    requiredSections: [SECTIONS[2]],
    spanActions: { secret: "remove", name: "restorable_mask", path: "restorable_mask", log: "restorable_mask" },
  };
}

/** 섹션마다 글이 있는지 본다. */
function errorsOf(title: string, body: string): IssueDraftValidationError[] {
  const errors: IssueDraftValidationError[] = title.trim() ? [] : [{ field: "title", label: null, kind: "empty" }];
  for (const label of SECTIONS) {
    const at = body.indexOf(`## ${label}`);
    const field = label === SECTIONS[2] ? "required_section" : "template_field";
    if (at < 0) errors.push({ field, label, kind: "missing" });
    else if (!body.slice(at + label.length + 3).split(/^## /m)[0]!.trim()) errors.push({ field, label, kind: "empty" });
  }
  return errors;
}

function preview(text: { title: string; body: string; spans: IssueDraftSpan[] }, labels: readonly string[]): IssueCreationPreview {
  const copy = { title: text.title, body: text.body };
  const markers: { marker: string; field: "title" | "body" }[] = [];
  for (const [index, span] of [...text.spans.entries()].sort(([, a], [, b]) => b.start - a.start)) {
    const mask = span.decision === "restorable_mask" || (span.decision === null && span.class !== "secret");
    const marker = `[[masked:${index + 1}]]`;
    if (mask) markers.unshift({ marker, field: span.field });
    copy[span.field] = copy[span.field].slice(0, span.start) + (mask ? marker : "[removed]") + copy[span.field].slice(span.end);
  }
  const errors = errorsOf(copy.title, copy.body);
  const hash = { version: 1, sha256: digest(JSON.stringify(copy)) };
  const approval = { sharedCopyHash: hash, policyVersion: "policy-7", templateVersion: "template-3" };
  const missingSections = errors.flatMap((error) => (error.field !== "title" && error.label ? [error.label] : []));
  const readiness: IssueDraftReadiness = { status: "assessed", assessment: {
    previewOnly: true, readiness: errors.length ? "needs_info" : "ready", summary: errors.length ? "완료 기준이 없어서 자동화가 시작할 수 없습니다." : "자동화를 시작할 조건을 갖췄습니다.",
    missingSections, errors: [], riskClass: "normal", riskSummary: "보통", effectiveMode: "propose", assumedMode: labels.includes("akra:auto") ? "auto" : "propose",
    modeSummary: labels.includes("akra:auto") ? "예상 라벨 기준: 자동 진행" : "제안만 합니다. 사람이 시작합니다.",
    expectedGates: [
      { gate: "start", action: "human", summary: "시작", actionSummary: "사람이 확인합니다" },
      { gate: "delivery", action: "human", summary: "전달", actionSummary: "사람이 확인합니다" },
      { gate: "merge", action: "human", summary: "머지", actionSummary: "사람이 확인합니다" },
    ],
    reasons: [{ code: "execution_grant_required", summary: "만든 뒤 현재 이슈와 자격을 다시 확인합니다." }],
    policyVersion: "policy-7", disclosurePolicyVersion: "disclosure-2", sharedCopyHash: hash,
  } };
  return {
    preview: { status: "ready", sharedCopy: copy, markers, errors, validatorAbsent: false, publishable: errors.length === 0, approval, readiness },
    approval: errors.length === 0 ? { ...approval, repository: reference, intentId: intent!.intentId } : null,
  };
}

const confirmed = (): IssueCreationIntent => (intent = { ...intent!, state: "confirmed", created: { issue: { ...reference, issueId: "I_231" }, locator: { owner: "example", repository: "shop-api", number: 231 }, url: RESULT_URL } });

function issue(method: string, params: unknown, stage: string): GatewayAnswer | undefined {
  const input = params as { text: { title: string; body: string; spans: IssueDraftSpan[] }; expectedLabels?: string[]; intentId?: string; approval?: unknown };
  switch (method) {
    case "akra/issue/create/open": return { result: opened(stage) };
    case "akra/issue/create/preview": return { result: preview(input.text, input.expectedLabels ?? []) };
    case "akra/issue/create/publish": {
      // Gateway 와 같은 순서로 막는다: 지금 의도인가, 이미 보냈는가, 승인이 지금 공유본의 것인가.
      const refused = (reason: string) => ({ result: { status: "refused", reason } });
      if (!intent || input.intentId !== intent.intentId) return refused("intent_not_current");
      if (intent.state !== "prepared") return refused("intent_requires_confirmation");
      const checked = preview(input.text, []);
      if (!checked.approval) return { result: { status: "blocked", preview: checked } };
      if (JSON.stringify(input.approval) !== JSON.stringify(checked.approval)) return refused("approval_mismatch");
      if (checked.preview.status === "ready") intent = { ...intent!, sharedCopy: checked.preview.sharedCopy };
      if (stage === "lost") {
        intent = { ...intent, state: "needs_confirmation" };
        return { error: { code: -32000, message: "답을 받기 전에 연결이 끊겼습니다." } };
      }
      return { result: { status: "confirmed", intent: confirmed() } };
    }
    case "akra/issue/create/recheck": case "akra/issue/create/confirm": return { result: confirmed() };
    case "akra/issue/create/restart": intent = begin("write", intent!.intentId); return { result: { ...opened("write") } };
    default: return undefined;
  }
}

const TURN: Turn = {
  id: "turn_1", rootTurnId: null, itemsView: "full", status: "completed", error: null, startedAt: T0 - 300, completedAt: T0 - 240, durationMs: 60_000,
  items: [
    { type: "userMessage", id: "item_u", clientId: null, content: [{ type: "text", text: "재고가 음수가 되는 까닭을 찾아 줘.", text_elements: [] }] },
    { type: "agentMessage", id: "item_a", text: REPLY, phase: null, moderation: null, memoryCitation: null, delivery: null, questions: null },
  ],
};
const THREAD: Thread = {
  id: "thr_negative", sessionId: "ses_negative", forkedFromId: null, parentThreadId: null, preview: "음수 재고", ephemeral: false, section: null, sectionEnteredAt: null,
  projectId: null, historyMode: "paginated", modelProvider: "openai", model: "gpt-6-luna", reasoningEffort: null, createdAt: T0 - 300, updatedAt: T0 - 240, recencyAt: null,
  status: { type: "idle" }, path: null, cwd: WORKSPACE, cliVersion: "0.0.0", originator: null, source: "appServer", threadSource: null, agentNickname: null, agentRole: null,
  gitInfo: null, name: "재고가 음수가 되는 주문", turns: [],
};

export function answer(method: string, params: unknown, stage: string): GatewayAnswer | undefined {
  if (method === "thread/list") return { result: { data: [THREAD], nextCursor: null, backwardsCursor: null } };
  if (method === "thread/resume" || method === "thread/read") return { result: { thread: THREAD, model: THREAD.model, modelProvider: "openai", serviceTier: null, cwd: WORKSPACE } };
  if (method === "thread/turns/list") return { result: { data: [TURN], nextCursor: null, backwardsCursor: null } };
  return issue(method, params, stage);
}
export const bridge: BridgeFixtures = {
  "github.summary": { login: "example", myPullRequests: [], reviewRequests: [] },
  "github.repository": REPOSITORY,
};
