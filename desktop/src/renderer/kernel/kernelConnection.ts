// 같은 Gateway 접속에서 저장소 커널에 한 번 붙고, 열린 패널의 관심 영역만 읽는다.
// 개요와 이슈 목록은 서로 다른 조회 계약을 쓰며, 이슈를 읽는 동안 모델 턴을 만들지 않는다.
import { JsonRpcError, type JsonRpcClient } from "../rpc/jsonRpcClient";
import { verificationBlockReason, verificationTargetKey, type TaskVerificationRequests, type TaskVerificationRequestView, type TaskVerificationTarget } from "./taskVerificationActions";
import type { ConfirmTaskCriterionWaiverRequest, ConfirmIssueBindingResumeRequest, ConfirmIssueAutonomyRequest, ConfirmIssueAutomationModeRequest, ConfirmIssueDecisionRequest, IssueConfirmationResponse } from "../../shared/issueConfirmation";
import type { ConfirmIssueCommentRequest } from "../../shared/issueConfirmation";
import { waiverBlockReason, waiverReasonValid, type TaskCriterionWaiverRequestView, type TaskCriterionWaiverTarget, type TaskCriterionWaiverOutcome } from "./taskCriterionWaiver";
import type { IssueAutonomyLevel, IssueCommandOutcome, IssueConversationTarget, IssueInterventionName } from "./issueInteractions";
import {
  type AttachResponse,
  type AttentionItem,
  type KernelQueryAnswer,
  type CommandResponse,
  type IssueDecisionFactRecord,
  type AutoFollowSettings,
  type IssueAutomationAnswer,
  type IssueAutomationModeRecord,
  type IssueAutomationPolicyAnswer,
  type IssueDetailAnswer,
  type IssueEventProvider,
  type IssueEventReference,
  type IssuesPageAnswer,
  KERNEL_METHOD,
  KERNEL_UNAVAILABLE,
  KERNEL_VIEW_QUERIES,
  type KernelCommand,
  type KernelEvent,
  type KernelViewAnswer,
  type ParallelState,
  type PlanningState,
  type ThreadActivity,
} from "./protocol";
import { sendKernelCommand } from "./sendKernelCommand";
import { hasValidIssueAutonomy, hasValidIssueExecutionTracking, hasValidIssueInteractions } from "./issuePresentationValidation";
import { currentIssueArbiterNotice, isIssueArbiterWaitReason, type IssueArbiterFinishedRecord } from "./issueArbiter";
import { hasValidBindingPause, isBindingPauseReceipt, bindingPauseRequestNotice, preserveNewerBindingPause } from "./issueBindingPause";
import { hasValidPlanningEvidence } from "./taskEvidenceValidation";

export type PrCreationOfferDecision = "register" | "ignore_once";
/**
 * 커널이 답한 제안의 지금 상태이다. 다른 창이 먼저 정했으면 그 상태이다. "revalidated" 는 새 커밋으로 다시 연 제안이고,
 * "superseded" 는 보던 판이 낡은 제안이다: 둘 다 목록을 다시 읽어 새 판에서 다시 정한다.
 */
type PrCreationOfferState = "registered" | "ignored" | "expired" | "evidence_changed" | "revalidated" | "superseded";
export interface PrCreationOfferOutcome {
  state: PrCreationOfferState;
  /** 이번 결정이 등록했을 때만 있다. */
  review?: "started" | "review_off" | "unavailable";
}

/** 항목의 대상은 `<저장소>#<번호>` 이고 판은 숫자이다. 다른 모양은 보내지 않는다. */
export function prCreationOfferTarget(item: AttentionItem): { repository: string; number: number; revision: number } | null {
  if (item.cause !== "pr_creation_offered" || item.subject.kind !== "pull_request") return null;
  const match = /^([A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+)#([1-9][0-9]*)$/.exec(item.subject.id);
  const revision = Number(item.revision);
  const [, repository, number] = match ?? [];
  if (!repository || !number || !Number.isSafeInteger(revision) || revision < 1) return null;
  return { repository, number: Number(number), revision };
}

type KernelPhase = "idle" | "attaching" | "attached" | "failed";
export type KernelInterest = "overview" | "issues" | "delegation" | "issue_attention";
/** 마지막으로 수락한 planning 조회의 현재성이다. 증거의 의미는 커널이 판정한다. */
export type PlanningEvidenceFreshness = "current" | "refreshing" | "stale";
export type IssueCommandPending = "binding_pause" | "mode" | "sync" | "autonomy" | "decision" | "intervention" | "quota";

export interface IssueDecisionAttention {
  workspace: string;
  kernel: string;
  decisionId: string;
  issue: IssueEventReference;
  reminderId?: string;
  arbiter?: { eventId: string; outcome: "applied" | "waiting" };
}

export interface IssueConfirmationBridge {
  confirmTaskCriterionWaiver?(request: ConfirmTaskCriterionWaiverRequest): Promise<IssueConfirmationResponse>;
  confirmIssueDecision?(request: ConfirmIssueDecisionRequest): Promise<IssueConfirmationResponse>;
  confirmIssueAutonomy?(request: ConfirmIssueAutonomyRequest): Promise<IssueConfirmationResponse>;
  confirmIssueBindingResume?(request: ConfirmIssueBindingResumeRequest): Promise<IssueConfirmationResponse>;
  confirmIssueCommentRequest?(request: ConfirmIssueCommentRequest): Promise<IssueConfirmationResponse>;
}

export interface KernelIssuesView {
  automation: IssueAutomationAnswer | null;
  /** 서버가 정한 순서와 묶음을 가진 현재 한 페이지다. 이전 페이지를 합치지 않는다. */
  page: IssuesPageAnswer | null;
  selectedIssue: IssueEventReference | null;
  detail: IssueDetailAnswer | null;
  detailLoading: boolean;
  detailError: string | null;
  /** 현재 선택 또는 catalog 판에 맞는 상세를 다시 읽고 있다. 저장된 triage.stale과는 별개다. */
  detailStale: boolean;
  policy: IssueAutomationPolicyAnswer | null;
  policyLoading: boolean;
  policyError: string | null;
  loading: boolean;
  pageNumber: number;
  canGoBack: boolean;
  commandPending: IssueCommandPending | null;
  notice: string | null;
  error: string | null;
  /** 보이는 페이지가 새 revision보다 오래되었거나 다시 읽기에 실패했다. */
  stale: boolean;
}

const EMPTY_KERNEL_ISSUES: KernelIssuesView = {
  automation: null,
  page: null,
  selectedIssue: null,
  detail: null,
  detailLoading: false,
  detailError: null,
  detailStale: false,
  policy: null,
  policyLoading: false,
  policyError: null,
  loading: false,
  pageNumber: 1,
  canGoBack: false,
  commandPending: null,
  notice: null,
  error: null,
  stale: false,
};

export interface ParallelControlView {
  pending: "enable" | "disable" | null;
  notice: string | null;
  error: string | null;
  uncertain: boolean;
}

/** 더 알릴 것이 없는 성공이다. 다른 화면으로 가면 숨긴다. */
export const ISSUE_DONE_NOTICE = "요청을 처리했습니다.";
const EMPTY_PARALLEL_CONTROL: ParallelControlView = { pending: null, notice: null, error: null, uncertain: false };

export interface KernelView {
  phase: KernelPhase;
  workspace: string | null;
  /** 붙은 커널의 저장소 신원이다. */
  kernel: string | null;
  message: string | null;
  threads: ThreadActivity[];
  autoFollow: AutoFollowSettings | null;
  planning: PlanningState | null;
  planningEvidenceFreshness: PlanningEvidenceFreshness;
  taskVerificationRequests: TaskVerificationRequests;
  taskCriterionWaiverRequests: Readonly<Record<string, TaskCriterionWaiverRequestView>>;
  parallel: ParallelState | null;
  /** 위임 장부의 판이다 (`delegations` 이벤트). 바뀌면 열린 대화의 dot 일을 다시 읽는다. */
  delegationsRevision?: number;
  parallelControl: ParallelControlView;
  issues: KernelIssuesView;
  /** 현재 저장소 스트림에서 받은 결정 좌표만 보관한다. 질문과 답변 본문은 없다. */
  issueAttention: IssueDecisionAttention[];
  /** null means not yet read or unavailable; never pretend it is empty. */
  attentionItems: readonly AttentionItem[] | null;
  /** 마지막 조회가 실패했다. 저장소를 옮기거나 아직 읽지 않아서 null 인 것과 구별한다. */
  attentionFailed?: boolean;
  /** 현재 조회로 검증한 중재 결과 알림이다. 열린 결정 목록과 별도로 보관한다. */
  issueArbiterNotices: IssueDecisionAttention[];
}

export const EMPTY_KERNEL_VIEW: KernelView = {
  phase: "idle",
  workspace: null,
  kernel: null,
  message: null,
  threads: [],
  autoFollow: null,
  planning: null,
  planningEvidenceFreshness: "stale",
  taskVerificationRequests: {},
  taskCriterionWaiverRequests: {},
  parallel: null,
  parallelControl: EMPTY_PARALLEL_CONTROL,
  issues: EMPTY_KERNEL_ISSUES,
  issueAttention: [],
  attentionItems: null,
  issueArbiterNotices: [],
};

export interface KernelStore {
  getKernel(): KernelView;
  setKernel(view: KernelView): void;
}

interface IssueRequestToken {
  connection: number;
  interest: number;
  request: number;
}

interface IssuePageRequest {
  token: IssueRequestToken;
  after: string | null;
}

interface IssueDetailRequest {
  token: IssueRequestToken;
  issue: IssueEventReference;
}

const CLIENT_NAME = "akra-desktop";
const ISSUE_PAGE_SIZE = 50;

function failureMessage(error: unknown): string {
  if (error instanceof JsonRpcError && error.code === KERNEL_UNAVAILABLE) {
    return `커널에 붙을 수 없습니다. 같은 저장소에서 TUI 가 실행 중이면 TUI 를 닫으세요. (${error.message})`;
  }
  return error instanceof Error ? error.message : String(error);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** 표시 계약의 모양만 검사한다. 상태·이유·묶음의 의미는 서버가 정한다. */
function isIssuesPageAnswer(value: unknown): value is IssuesPageAnswer {
  if (!isRecord(value) || value.type !== "issues") return false;
  if (value.status === "unavailable") return true;
  if (value.status !== "ready" || !Number.isSafeInteger(value.revision) || Number(value.revision) < 0) return false;
  if (!Array.isArray(value.items) || !Array.isArray(value.groups)) return false;
  if (value.next_after !== undefined && value.next_after !== null && typeof value.next_after !== "string") return false;
  if (!value.items.every((item: unknown) => {
    if (!isRecord(item) || !isIssueReference(item.issue) || !isRecord(item.presentation)) return false;
    const shown = item.presentation;
    if (shown.number !== null && (!Number.isSafeInteger(shown.number) || Number(shown.number) < 1)) return false;
    if (shown.title !== null && typeof shown.title !== "string") return false;
    if (shown.url !== null && typeof shown.url !== "string") return false;
    return isRecord(shown.status) && typeof shown.status.code === "string" && typeof shown.status.label === "string"
      && isRecord(shown.reason) && typeof shown.reason.code === "string" && typeof shown.reason.summary === "string";
  })) return false;
  const indices = new Set<number>();
  const itemCount = value.items.length;
  for (const group of value.groups as unknown[]) {
    if (!isRecord(group) || typeof group.id !== "string" || typeof group.label !== "string" || !Array.isArray(group.item_indices)) return false;
    for (const index of group.item_indices as unknown[]) {
      if (typeof index !== "number" || !Number.isSafeInteger(index) || index < 0 || index >= itemCount || indices.has(index)) return false;
      indices.add(index);
    }
  }
  return indices.size === itemCount;
}

function isNamedValue(value: unknown, names: readonly string[]): value is string {
  return typeof value === "string" && names.includes(value);
}

/** 커널은 128자를 넘는 키를 거절한다. 긴 이름은 해시로 줄인다: 같은 결정은 어느 창에서나 같은 키여야 한다. */
async function shortKeyName(name: string): Promise<string> {
  if (name.length <= 100) return name;
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(name));
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** 생성된 타입의 모든 이름을 요구한다. 커널에 제공자가 생기면 여기에 적을 때까지 컴파일되지 않는다. */
const ISSUE_PROVIDERS: Record<IssueEventProvider, true> = { github: true, jira: true, linear: true };

function isIssueReference(value: unknown): value is IssueEventReference {
  if (!isRecord(value) || !isNamedValue(value.provider, Object.keys(ISSUE_PROVIDERS)) || !isRecord(value.project_scope)) return false;
  return [value.server_id, value.repository_id, value.issue_id, value.project_scope.workspace_dir]
    .every((part) => typeof part === "string" && part.length > 0 && part.trim() === part && !/[\u0000-\u001f\u007f]/.test(part));
}

/** 표시 번호나 URL 대신 서버가 반환한 안정 좌표 전체를 비교한다. */
function sameIssue(left: IssueEventReference | null, right: IssueEventReference): boolean {
  return left !== null && left.provider === right.provider && left.server_id === right.server_id
    && left.repository_id === right.repository_id && left.issue_id === right.issue_id
    && left.project_scope.workspace_dir === right.project_scope.workspace_dir;
}

function isRevision(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

function hasCoherentReport(value: Record<string, unknown>): boolean {
  if (value.report === undefined || value.report === null) return true;
  const report = value.report;
  return isRecord(report) && report.revision === value.revision
    && ["total", "automatic_start", "human_approval", "deferred", "excluded", "needs_info", "unknown", "observation_only", "stale", "untriaged", "blocked"]
      .every((key) => isRevision(report[key]));
}

function isIssueDetailAnswer(value: unknown): value is IssueDetailAnswer {
  if (!isRecord(value) || value.type !== "issue") return false;
  if (value.status === "unavailable") return true;
  if (!isRevision(value.revision) || !hasCoherentReport(value)) return false;
  if (value.status === "not_found") return true;
  if (value.status !== "ready" || !isRecord(value.item)) return false;
  const item = value.item;
  // 목록과 같은 표시 계약을 재사용하고, 상세에서 실제로 그릴 공유본의 모양도 확인한다.
  if (!isIssuesPageAnswer({ type: "issues", status: "ready", revision: value.revision, items: [item], groups: [{ id: "detail", label: "", item_indices: [0] }] })) return false;
  if (!isRecord(item.issue) || !hasValidIssueInteractions(value, item.issue) || !hasValidIssueExecutionTracking(value)) return false;
  if (!isRecord(item.current)) return false;
  if (item.current.status === "observed") {
    if (!isRecord(item.current.content)) return false;
    const content = item.current.content;
    if (content.kind === "shared") {
      if (!isRecord(content.shared_copy) || typeof content.shared_copy.title !== "string" || typeof content.shared_copy.body !== "string") return false;
    } else if (content.kind !== "withheld") return false;
  } else if (!isNamedValue(item.current.status, ["unknown", "not_yet_observed"])) return false;
  if (item.triage === undefined || item.triage === null) return true;
  const triage = item.triage;
  return isRecord(triage) && typeof triage.stale === "boolean"
    && Array.isArray(triage.gates) && triage.gates.every((gate: unknown) => isRecord(gate)
      && isNamedValue(gate.gate, ["start", "spec", "plan", "delivery", "merge", "close"])
      && isNamedValue(gate.action, ["human", "timeout_default", "timeout_arbiter", "auto"])
      && typeof gate.enabled === "boolean" && isRevision(gate.gate_revision) && gate.gate_revision > 0)
    && Array.isArray(triage.reasons) && triage.reasons.every((reason: unknown) => isRecord(reason)
      && typeof reason.code === "string" && typeof reason.summary === "string" && typeof reason.next_summary === "string" && Array.isArray(reason.next));
}

function isIssueAutomationPolicyAnswer(value: unknown): value is IssueAutomationPolicyAnswer {
  if (!isRecord(value) || value.type !== "issue_automation_policy") return false;
  if (value.status === "unavailable") return true;
  // 서버의 대표 checkout은 attach 요청의 worktree/하위 폴더와 다를 수 있다.
  if (typeof value.workspace !== "string" || value.workspace.trim().length === 0) return false;
  if (!Array.isArray(value.files) || !value.files.every((file: unknown) => isRecord(file)
    && isNamedValue(file.scope, ["user", "project"]) && typeof file.label === "string"
    && (file.path === null || typeof file.path === "string")
    && isNamedValue(file.status, ["missing", "readable", "unavailable"])
    && (file.open_target === null || file.open_target === file.scope))) return false;
  if (value.status === "policy_blocked") {
    const blocked = value.blocked;
    return isRecord(blocked) && isNamedValue(blocked.scope, ["user", "project", "effective"])
      && typeof blocked.field === "string" && typeof blocked.reason === "string" && typeof blocked.summary === "string"
      && typeof blocked.next_summary === "string" && Array.isArray(blocked.file_scopes)
      && blocked.file_scopes.every((scope: unknown) => scope === "user" || scope === "project");
  }
  return value.status === "ready" && typeof value.version === "string" && Array.isArray(value.settings)
    && value.settings.every((setting: unknown) => isRecord(setting) && typeof setting.key === "string"
      && typeof setting.label === "string" && typeof setting.value === "string"
      && isNamedValue(setting.resolution, ["default", "override", "minimum", "maximum", "and", "intersection", "union", "cap", "derived"])
      && typeof setting.resolution_summary === "string" && Array.isArray(setting.origins)
      && setting.origins.every((origin: unknown) => isRecord(origin)
        && isNamedValue(origin.scope, ["builtin", "user", "project"]) && typeof origin.label === "string"));
}

export class KernelConnection {
  private wanted: string | null = null;
  private interests = new Set<KernelInterest>();
  private connected = false;
  private generation = 0;
  private attentionRequest = 0;
  private attentionRead: { generation: number; dirty: boolean } | null = null;
  private overviewGeneration = 0;
  private overviewRequest = 0;
  private planningEvidenceRequest = 0;
  private scheduledEvidenceRefresh: { generation: number; interest: number } | null = null;
  /** resync는 조회 응답을 대체하지만, 명시적인 planning 새로 고침 요청을 취소하지 않는다. */
  private overviewRefreshRequest = 0;
  private readonly eventCounts = new Map<string, number>();
  /** PR 생성 제안의 결정마다 실패나 결과 없는 재전송 뒤에 올린 시도 번호이다. 키의 끝에 붙는다. */
  private readonly prOfferAttempts = new Map<string, number>();
  private readonly decisionRevisions = new Map<string, number>();
  private readonly decisionReminders = new Set<string>();
  private readonly bindingPauseEvents = new Set<string>();
  private readonly resolvedDecisions = new Set<string>();
  private readonly arbiterEvents = new Set<string>();
  private readonly pendingArbiterEvents = new Map<string, symbol>();
  private readonly arbiterNoticeRevisions = new Map<string, number>();
  private scheduledIssueRefresh = false;
  private readonly taskCriterionWaiverAttempts = new Map<string, { workspace: string; kernel: string; target: TaskCriterionWaiverTarget; request: ConfirmTaskCriterionWaiverRequest; view: TaskCriterionWaiverRequestView }>();
  private readonly taskVerificationAttempts = new Map<string, { workspace: string; kernel: string; target: TaskVerificationTarget; view: TaskVerificationRequestView }>();

  private issuesGeneration = 0;
  private issueStateRequest = 0;
  private issuePageRequest = 0;
  private issueDetailRequest = 0;
  private issuePolicyRequest = 0;
  /** 마지막 정책 요청이 시작될 때 알고 있던 catalog 판이다. 목록/상세의 최고 판과 별도로 유지한다. */
  private policyKnownRevision = -1;
  private scheduledPolicyRefresh: IssueRequestToken | null = null;
  private issueCommandRequest = 0;
  private activeIssuePage: IssuePageRequest | null = null;
  private activeIssueDetail: IssueDetailRequest | null = null;
  private detailKnownRevision = 0;
  private latestIssueRevision = 0;
  private currentIssueCursor: string | null = null;
  private previousIssueCursors: Array<string | null> = [];
  private issueStateError: string | null = null;
  private issuePageError: string | null = null;
  private issueCommandError: string | null = null;
  /** 끊기기 전에 붙어 있던 커널이다. 다시 붙은 커널이 같을 때만 고른 이슈를 이어 간다. */
  private disconnectedKernel: string | null = null;
  /** 답을 기다리는 이슈 개입이다. 패널을 닫았다 열어도 같은 개입을 다시 보내지 못하게 한다. */
  private sentIntervention: IssueRequestToken | null = null;
  /** 같은 저장소·커널의 결과 불명 안내만 재접속 뒤 유지한다. 명령이나 본문은 저장하지 않는다. */
  private uncertainIssueOutcome: { workspace: string; kernel: string; notice: string } | null = null;

  constructor(
    private readonly client: JsonRpcClient,
    private readonly store: KernelStore,
    private readonly confirmIssueAutomationMode?: (request: ConfirmIssueAutomationModeRequest) => Promise<IssueConfirmationResponse>,
    private readonly confirmations: IssueConfirmationBridge = {},
  ) {}

  /** 같은 폴더에서는 관심 영역만 바꾸고, 관심 영역이 없으면 커널에서 뗀다. */
  async show(workspace: string | null, interests: readonly KernelInterest[] = ["overview"]): Promise<void> {
    const next = new Set(interests);
    const wanted = next.size === 0 ? null : workspace;
    const sameWorkspace = wanted === this.wanted;
    const overviewChanged = next.has("overview") !== this.interests.has("overview");
    const issuesChanged = next.has("issues") !== this.interests.has("issues");
    const attentionChanged = next.has("issue_attention") !== this.interests.has("issue_attention");
    // 붙지 못했으면 관심 영역이 같아도 다시 붙는다: 패널을 다시 여는 것이 다시 시도이다.
    if (sameWorkspace && !overviewChanged && !issuesChanged && !attentionChanged && this.store.getKernel().phase !== "failed") return;

    const previous = this.wanted;
    if (!sameWorkspace) { this.uncertainIssueOutcome = null; this.sentIntervention = null; this.interruptTaskVerificationRequests(); }
    this.wanted = wanted;
    this.interests = next;
    if (attentionChanged || !sameWorkspace) {
      this.attentionRequest += 1;
      this.store.setKernel({ ...this.store.getKernel(), attentionItems: null, attentionFailed: false });
    }
    if (overviewChanged || !sameWorkspace) {
      this.overviewGeneration += 1;
      this.overviewRequest += 1;
      this.overviewRefreshRequest += 1;
      this.invalidatePlanningEvidence();
      this.updateParallelControl(EMPTY_PARALLEL_CONTROL);
    }
    if (issuesChanged || !sameWorkspace) this.invalidateIssues();
    if (!sameWorkspace) {
      this.generation += 1;
      this.decisionRevisions.clear();
      this.decisionReminders.clear();
      this.bindingPauseEvents.clear();
      this.resolvedDecisions.clear();
      this.arbiterEvents.clear();
      this.pendingArbiterEvents.clear();
      this.arbiterNoticeRevisions.clear();
      this.store.setKernel({ ...this.store.getKernel(), issueAttention: [], issueArbiterNotices: [] });
    }
    this.store.setKernel({ ...this.store.getKernel(), message: null });

    if (wanted === null) {
      this.store.setKernel(EMPTY_KERNEL_VIEW);
      if (previous !== null && this.connected) {
        await this.client.request(KERNEL_METHOD.detach, {}).catch(() => undefined);
      }
      return;
    }
    if (sameWorkspace && this.store.getKernel().phase === "attached") {
      this.restoreUncertainIssueOutcome();
      if (attentionChanged && next.has("issue_attention")) this.scheduleAttentionRead();
      await Promise.all([
        overviewChanged && next.has("overview") ? this.readOverview(true) : Promise.resolve(),
        issuesChanged && next.has("issues") ? this.refreshIssues() : Promise.resolve(),
      ]);
      return;
    }
    if (!sameWorkspace || this.store.getKernel().phase !== "attaching") await this.attach();
  }

  connectionChanged(connected: boolean): void {
    this.interruptTaskVerificationRequests();
    this.connected = connected;
    this.generation += 1;
    this.pendingArbiterEvents.clear();
    this.overviewGeneration += 1;
    this.overviewRequest += 1;
    this.overviewRefreshRequest += 1;
    this.invalidatePlanningEvidence();
    this.eventCounts.clear();
    const { kernel, issues: { selectedIssue } } = this.store.getKernel();
    this.disconnectedKernel = kernel ?? this.disconnectedKernel;
    this.sentIntervention = null;
    this.invalidateIssues();
    // 잠깐 끊겨도 상세를 닫지 않는다. 닫으면 쓰던 답변을 잃는다.
    if (selectedIssue) this.updateIssues({ selectedIssue, detailStale: true });
    void this.attach();
  }

  /** 확인 목록을 다시 읽는다. 이벤트 없이 바뀐 항목 (dot 계량 가드의 멈춤) 을 보인다. */
  refreshAttention(): void {
    this.scheduleAttentionRead();
  }

  /** 붙지 못했으면 어느 패널에서나 다시 붙는다. 붙어 있으면 개요를 요청한 패널에서만 planning 큐를 다시 읽게 한다. */
  async refresh(): Promise<void> {
    if (this.store.getKernel().phase !== "attached") {
      if (this.connected && this.store.getKernel().phase !== "attaching") await this.attach();
      return;
    }
    if (this.interests.has("overview")) await this.readOverview(true);
  }

  async reviewEvidence(confirm: () => Promise<void>): Promise<void> {
    const generation = this.generation;
    await confirm();
    if (generation === this.generation) this.schedulePlanningEvidenceRead();
  }

  /** 명시적인 사용자 동작만 풀을 제어한다. 접수 응답으로 enabled를 추정하지 않는다. */
  async setParallelEnabled(enabled: boolean): Promise<void> {
    const view = this.store.getKernel();
    if (!this.canRead("overview") || view.parallel === null || view.parallelControl.pending !== null || view.parallelControl.uncertain) return;
    const generation = this.generation;
    const interest = this.overviewGeneration;
    // 대기열 거절은 앞선 조회보다 먼저 도착할 수 있다. 실패 뒤에도 명령 전 상태가 확정값으로 되돌아오면 안 된다.
    this.overviewRequest += 1;
    let stateRequest: number | null = null;
    let stateEvents = 0;
    this.updateParallelControl({ pending: enabled ? "enable" : "disable", notice: null, error: null });
    try {
      const response = await sendKernelCommand(this.client, { type: enabled ? "enable_parallel" : "disable_parallel" });
      if (!this.overviewScopeCurrent(generation, interest)) return;
      if (response.rejection) throw new Error(response.rejection.message);
      if (response.failure) throw new Error(response.failure);
      if (!response.processed) throw new Error("커널이 요청을 접수하지 못했습니다.");
      this.updateParallelControl({ notice: enabled
        ? "시작 요청을 접수했습니다. 준비 검사 결과와 실행 상태를 확인하세요."
        : "중단 요청을 접수했습니다. 현재 실행 상태를 확인하세요.", uncertain: true });
      // 명령보다 오래된 overview 응답이 이 조회나 후속 이벤트를 덮지 못하게 한다.
      stateRequest = ++this.overviewRequest;
      stateEvents = this.eventCounts.get("parallel") ?? 0;
      const state = await this.client.request<KernelViewAnswer>(KERNEL_METHOD.query, { query: { type: "parallel" } });
      if (!this.overviewCurrent(generation, interest, stateRequest)) return;
      if ((this.eventCounts.get("parallel") ?? 0) !== stateEvents) return;
      if (state.type !== "parallel" || typeof state.enabled !== "boolean") throw new Error("커널의 병렬 상태 응답을 확인할 수 없습니다.");
      this.applyOverview(state);
    } catch (error) {
      const latestStateRead = stateRequest === null || (stateRequest === this.overviewRequest
        && (this.eventCounts.get("parallel") ?? 0) === stateEvents);
      if (this.overviewScopeCurrent(generation, interest) && latestStateRead) {
        this.updateParallelControl({ uncertain: true, error: "병렬 실행 요청의 처리 결과를 확인하지 못했습니다: " + failureMessage(error) + " 새로 고침으로 현재 상태를 확인하세요." });
      }
    } finally {
      if (this.overviewScopeCurrent(generation, interest)) this.updateParallelControl({ pending: null });
    }
  }


  /** Only an explicit click can reserve a verification. Unknown replies reuse the same logical request; a confirmed replay ends it. */
  async requestTaskVerification(target: TaskVerificationTarget): Promise<void> {
    const view = this.store.getKernel();
    if (!this.canRead("overview") || !view.workspace || !view.kernel) return;
    const key = JSON.stringify([view.workspace, view.kernel, verificationTargetKey(target)]);
    const previous = this.taskVerificationAttempts.get(key);
    if (verificationBlockReason(view.planning?.task_evidence, view.planningEvidenceFreshness, target, previous?.view)) return;
    const generation = this.generation;
    const requestId = previous?.view.status === "unknown" ? previous.view.requestId : crypto.randomUUID();
    const attempt = {
      workspace: view.workspace, kernel: view.kernel, target,
      view: { status: "sending", requestId, attemptId: previous?.view.status === "unknown" ? previous.view.attemptId : null,
        message: "확인 요청을 보내고 있습니다." } as TaskVerificationRequestView,
    };
    this.taskVerificationAttempts.set(key, attempt);
    this.syncTaskVerificationRequests();
    try {
      const response = await this.client.request<CommandResponse>(KERNEL_METHOD.command, {
        command: { type: "request_task_verification", ...target, request_id: requestId },
        idempotency_key: requestId,
      });
      if (generation !== this.generation || this.taskVerificationAttempts.get(key) !== attempt) return;
      if (response.rejection || response.failure) {
        attempt.view = { ...attempt.view, status: "rejected", message: "요청이 거절되었습니다. 현재 작업과 완료 기준을 다시 확인해 주세요." };
      } else if (response.processed === true && response.result?.type === "task_verification_requested") {
        attempt.view = { ...attempt.view, status: "accepted", attemptId: response.result.attempt_id,
          message: "검증 요청을 접수했습니다. 실행 결과는 커널 조회로 확인합니다." };
      } else if (response.processed === true && response.operation?.replayed === true) {
        // A real replay answers with the receipt only (no result), so the original attempt cannot be named here.
        attempt.view = { ...attempt.view, status: "replayed",
          message: `같은 요청은 이미 처리되었습니다 (연산 ${response.operation.op_id}). 결과는 커널 조회로 확인하며, 필요하면 새 검증을 요청할 수 있습니다.` };
      } else {
        attempt.view = { ...attempt.view, status: "unknown", message: "요청의 처리 결과를 확인하지 못했습니다. 상태를 조회한 뒤 같은 요청을 다시 확인할 수 있습니다." };
      }
    } catch {
      if (generation !== this.generation || this.taskVerificationAttempts.get(key) !== attempt) return;
      attempt.view = { ...attempt.view, status: "unknown", message: "응답을 받지 못했습니다. 상태를 조회한 뒤 같은 요청을 다시 확인할 수 있습니다." };
    } finally {
      if (generation === this.generation && this.taskVerificationAttempts.get(key) === attempt) {
        this.syncTaskVerificationRequests();
        this.schedulePlanningEvidenceRead();
      }
    }
  }

  private interruptTaskVerificationRequests(): void {
    for (const attempt of this.taskCriterionWaiverAttempts.values()) {
      if (attempt.view.status === "confirming") attempt.view = { status: "unknown", message: "연결이 바뀌어 면제 결과를 확인하지 못했습니다. 새로 고침으로 현재 상태를 확인하세요." };
    }
    for (const attempt of this.taskVerificationAttempts.values()) {
      if (attempt.view.status === "sending") attempt.view = { ...attempt.view, status: "unknown",
        message: "연결이 바뀌어 요청 결과를 확인하지 못했습니다. 상태를 조회한 뒤 같은 요청을 다시 확인할 수 있습니다." };
    }
  }


  /** Renderer supplies the target and reason; the private native bridge owns confirmation proof. */
  async waiveTaskCriterion(target: TaskCriterionWaiverTarget, reason: string): Promise<TaskCriterionWaiverOutcome> {
    const view = this.store.getKernel();
    if (!this.canRead("overview") || !view.workspace || !view.kernel) return "rejected";
    const key = JSON.stringify([view.workspace, view.kernel, verificationTargetKey(target)]);
    const previous = this.taskCriterionWaiverAttempts.get(key);
    if (waiverBlockReason(view.planning?.task_evidence, view.planningEvidenceFreshness, target)
      || previous?.view.status === "confirming" || previous?.view.status === "accepted") return "rejected";
    const retry = previous?.view.status === "unknown";
    if (!retry && !waiverReasonValid(reason)) return "rejected";
    const generation = this.generation;
    const request = retry ? previous.request : {
      workspace: view.workspace, taskId: target.task_id, criterionId: target.criterion_id, scopeId: target.scope_id,
      expectedAcceptanceRevision: target.expected_acceptance_revision, reason, requestId: crypto.randomUUID(), key: crypto.randomUUID(),
    };
    const attempt = { workspace: view.workspace, kernel: view.kernel, target, request,
      view: { status: "confirming", message: "시스템 확인" } as TaskCriterionWaiverRequestView };
    attempt.view.message = "시스템 확인 창에서 면제 대상과 사유를 확인해 주세요.";
    this.taskCriterionWaiverAttempts.set(key, attempt);
    this.syncTaskCriterionWaiverRequests();
    try {
      if (!this.confirmations.confirmTaskCriterionWaiver) {
        attempt.view = { status: "rejected", message: "이 창에서는 시스템 확인을 열 수 없습니다." };
        attempt.request = { ...attempt.request, reason: "" };
        return "rejected";
      }
      const result = await this.confirmations.confirmTaskCriterionWaiver(request);
      if (generation !== this.generation || this.taskCriterionWaiverAttempts.get(key) !== attempt) return "unknown";
      if (result.cancelled) {
        if (retry) {
          attempt.view = { status: "unknown", message: "이번 재확인을 취소했습니다. 이전 면제 요청의 적용 여부는 아직 확인되지 않았습니다." };
          return "unknown";
        }
        this.taskCriterionWaiverAttempts.delete(key);
        return "cancelled";
      }
      if ("outcome" in result) {
        attempt.view = { status: "unknown", message: "면제 요청의 결과를 확인하지 못했습니다. 현재 상태를 다시 읽고 같은 요청을 확인해 주세요." };
        return "unknown";
      }
      const response = result.response;
      if (response.rejection || response.failure) {
        attempt.view = { status: "rejected", message: "면제가 적용되지 않았습니다. 현재 완료 기준을 다시 확인해 주세요." };
        attempt.request = { ...attempt.request, reason: "" };
        return "rejected";
      }
      if (response.processed === true && response.result?.type === "criterion_waived") {
        attempt.view = { status: "accepted", message: "면제 요청을 처리했습니다. 현재 면제 상태를 다시 조회합니다." };
        attempt.request = { ...attempt.request, reason: "" };
        return "accepted";
      }
      attempt.view = { status: "unknown", message: "면제 처리 결과가 확정되지 않았습니다. 현재 상태를 다시 읽고 같은 요청을 확인해 주세요." };
      return "unknown";
    } catch {
      if (this.taskCriterionWaiverAttempts.get(key) === attempt) {
        attempt.view = { status: "unknown", message: "시스템 확인의 결과를 받지 못했습니다. 같은 요청으로 다시 확인할 수 있습니다." };
      }
      return "unknown";
    } finally {
      if (generation === this.generation) {
        this.syncTaskCriterionWaiverRequests();
        if (this.taskCriterionWaiverAttempts.get(key)?.view.status !== "confirming") this.schedulePlanningEvidenceRead();
      }
    }
  }

  private syncTaskCriterionWaiverRequests(): void {
    const view = this.store.getKernel();
    const requests: Record<string, TaskCriterionWaiverRequestView> = {};
    for (const attempt of this.taskCriterionWaiverAttempts.values()) {
      if (attempt.workspace === view.workspace && attempt.kernel === view.kernel) requests[verificationTargetKey(attempt.target)] = attempt.view;
    }
    this.store.setKernel({ ...view, taskCriterionWaiverRequests: requests });
  }

  private syncTaskVerificationRequests(): void {
    const view = this.store.getKernel();
    const requests: Record<string, TaskVerificationRequestView> = {};
    for (const attempt of this.taskVerificationAttempts.values()) {
      if (attempt.workspace === view.workspace && attempt.kernel === view.kernel) {
        requests[verificationTargetKey(attempt.target)] = attempt.view;
      }
    }
    this.store.setKernel({ ...view, taskVerificationRequests: requests });
  }

  private updateParallelControl(change: Partial<ParallelControlView>): void {
    const view = this.store.getKernel();
    this.store.setKernel({ ...view, parallelControl: { ...view.parallelControl, ...change } });
  }

  /** 상태와 첫 페이지를 다시 읽는다. 새로고침은 이전 페이지 이동 요청을 대체한다. */
  async refreshIssues(): Promise<void> {
    if (!this.canRead("issues")) {
      if (this.interests.has("issues") && this.connected && this.store.getKernel().phase !== "attaching") await this.attach();
      return;
    }
    this.issueCommandError = null;
    await Promise.all([
      this.readIssueAutomation(),
      this.readIssuesPage(null, [], null),
      this.refreshIssueAutomationPolicy(),
      this.refreshIssueDetail(),
    ]);
  }

  async nextIssuesPage(): Promise<void> {
    const view = this.store.getKernel().issues;
    if (!this.canNavigateIssues() || view.page?.status !== "ready" || !view.page.next_after) return;
    this.clearIssueSelection();
    await this.readIssuesPage(view.page.next_after, [...this.previousIssueCursors, this.currentIssueCursor], view.page.revision);
  }

  async previousIssuesPage(): Promise<void> {
    if (!this.canNavigateIssues() || this.previousIssueCursors.length === 0) return;
    const page = this.store.getKernel().issues.page;
    if (page?.status !== "ready") return;
    const after = this.previousIssueCursors.at(-1) ?? null;
    this.clearIssueSelection();
    await this.readIssuesPage(after, this.previousIssueCursors.slice(0, -1), page.revision);
  }

  /** 현재 페이지가 실제로 제공한 전체 안정 좌표만 선택한다. worktree 경로를 대표 workspace로 추론하지 않는다. */
  async selectIssue(issue: IssueEventReference): Promise<void> {
    const issues = this.store.getKernel().issues;
    if (!this.canRead("issues") || issues.stale || issues.page?.status !== "ready" || !isIssueReference(issue)) return;
    const selected = issues.page.items.find((item) => sameIssue(item.issue, issue))?.issue;
    if (!selected) return;
    if (sameIssue(issues.selectedIssue, selected) && (issues.detailLoading || (issues.detail !== null && !issues.detailStale))) return;
    this.clearIssueSelection();
    const reference = { ...selected, project_scope: { ...selected.project_scope } };
    this.updateIssues({ selectedIssue: reference });
    await this.readIssueDetail(reference);
  }

  /** 알림이 담은 전체 좌표를 같은 커널에서 다시 읽는다. 과거 카드의 텍스트는 재사용하지 않는다. */
  async selectIssueFromAttention(attention: IssueDecisionAttention): Promise<void> {
    if (!this.canRead("issues") || attention.workspace !== this.wanted || attention.kernel !== this.store.getKernel().kernel || !isIssueReference(attention.issue)) return;
    const issue = { ...attention.issue, project_scope: { ...attention.issue.project_scope } };
    // 같은 이슈 알림은 초안의 수명을 유지하고 최신 서버 표시만 다시 읽는다.
    if (!sameIssue(this.store.getKernel().issues.selectedIssue, issue)) this.clearIssueSelection();
    this.updateIssues({ selectedIssue: issue });
    await this.readIssueDetail(issue);
  }

  clearIssueSelection(): void {
    this.issueDetailRequest += 1;
    this.activeIssueDetail = null;
    this.detailKnownRevision = 0;
    this.updateIssues({ selectedIssue: null, detail: null, detailLoading: false, detailError: null, detailStale: false });
  }

  async refreshIssueDetail(): Promise<void> {
    if (!this.canRead("issues")) return this.refreshIssues();
    const issue = this.store.getKernel().issues.selectedIssue;
    if (issue !== null) await this.readIssueDetail(issue);
  }

  async refreshIssueAutomationPolicy(): Promise<void> {
    if (!this.canRead("issues")) return;
    const token = this.issueToken(++this.issuePolicyRequest);
    const revision = this.latestIssueRevision;
    this.policyKnownRevision = revision;
    this.scheduledPolicyRefresh = null;
    this.updateIssues({ policy: null, policyLoading: true, policyError: null });
    try {
      const policy = await this.client.request<unknown>(KERNEL_METHOD.query, { query: { type: "issue_automation_policy" } });
      if (!this.policyCurrent(token, revision)) return;
      if (!isIssueAutomationPolicyAnswer(policy)) throw new Error("정책 표시 계약을 읽을 수 없습니다. Gateway를 업데이트하거나 다시 시작해 주세요.");
      this.updateIssues({ policy });
    } catch (error) {
      if (this.policyCurrent(token, revision)) {
        this.updateIssues({ policy: null, policyError: "이슈 정책을 읽지 못했습니다: " + failureMessage(error) });
      }
    } finally {
      if (this.policyCurrent(token, revision)) this.updateIssues({ policyLoading: false });
    }
  }

  async setIssueAutomationMode(mode: IssueAutomationModeRecord): Promise<void> {
    await this.runIssueCommand({ type: "set_issue_automation_mode", mode }, "mode");
  }

  async syncIssues(): Promise<void> {
    await this.runIssueCommand({ type: "sync_issues" }, "sync");
  }

  /**
   * PR 생성 제안 하나를 정한다 (#2819). 키는 항목과 결정마다 고정이다: 다시 누르거나 다시 보내도 커널은 한 번만 실행한다.
   * 판이 바뀌었거나 이미 끝난 제안은 "superseded" 이다.
   */
  async decidePrCreationOffer(item: AttentionItem, decision: PrCreationOfferDecision): Promise<PrCreationOfferOutcome> {
    const target = prCreationOfferTarget(item);
    if (!target) throw new Error("PR 제안 항목을 읽을 수 없습니다.");
    const attemptKey = `${item.id}:${target.revision}:${decision}`;
    const keyName = await shortKeyName(attemptKey);
    try {
      // 재전송의 답에는 결과가 없다. 그때는 새 키로 한 번 더 보낸다: 끝난 제안은 바뀌지 않고 지금 상태를 답한다.
      for (let round = 0; round < 2; round += 1) {
        const attempt = this.prOfferAttempts.get(attemptKey) ?? 0;
        const key = `pr-offer:${keyName}:${attempt}`;
        const outcome = await this.sendPrCreationDecision(target, decision, key).catch((error: unknown) => {
          // 실패한 키는 다시 쓰지 않는다. 다시 누르면 새 키로 실제로 다시 실행한다.
          this.prOfferAttempts.set(attemptKey, attempt + 1);
          throw error;
        });
        if (outcome) return outcome;
        this.prOfferAttempts.set(attemptKey, attempt + 1);
      }
      throw new Error("커널이 이 제안의 지금 상태를 답하지 않았습니다.");
    } finally {
      this.scheduleAttentionRead();
    }
  }

  /** 결정 하나를 보낸다. 재전송이라 결과가 없으면 `null` 이다. */
  private async sendPrCreationDecision(target: { repository: string; number: number; revision: number }, decision: PrCreationOfferDecision, key: string): Promise<PrCreationOfferOutcome | null> {
    const response = await sendKernelCommand(this.client, { type: "decide_pr_creation_offer", ...target, decision }, key);
    if (response.rejection?.reason === "decision_superseded") return { state: "superseded" };
    if (response.rejection) throw new Error(response.rejection.message);
    if (response.failure) throw new Error(response.failure);
    if (!response.processed) throw new Error("커널이 요청을 접수하지 못했습니다.");
    const result = response.result?.type === "pr_creation_offer_decided" ? response.result : null;
    if (!result) return null;
    return result.review ? { state: result.resolution, review: result.review } : { state: result.resolution };
  }

  async retryIssueAccountQuota(lane: import("./protocol").IssueQuotaLane, revision: number): Promise<void> {
    await this.runIssueCommand({ type: "retry_issue_account_quota", lane, expected_revision: revision }, "quota");
  }

  async setIssueBindingPaused(paused: boolean): Promise<void> {
    const automation = this.store.getKernel().issues.automation;
    const current = automation?.status === "ready" ? automation.binding_pause : null;
    if (current?.status !== "ready" || current.pending || current.paused === paused) return;
    await this.runIssueCommand({ type: "set_issue_binding_paused", command_id: crypto.randomUUID(), binding_id: current.binding_id,
      paused, expected_revision: current.revision }, "binding_pause");
  }

  async setIssueAutonomy(level: IssueAutonomyLevel): Promise<void> {
    const automation = this.store.getKernel().issues.automation;
    const autonomy = automation?.status === "ready" ? automation.autonomy : null;
    if (autonomy?.status !== "ready" || autonomy.pending || !autonomy.choices.some((choice) => choice.level === level && choice.enabled)) return Promise.resolve();
    await this.runIssueCommand({ type: "set_issue_autonomy", command_id: crypto.randomUUID(), level }, "autonomy");
  }

  async answerIssueDecision(decisionId: string, option: string, note = "", criteria?: import("./protocol").TaskAcceptanceCriterion[]): Promise<void> {
    const issues = this.store.getKernel().issues;
    const detail = !issues.detailStale && issues.detail?.status === "ready" ? issues.detail : null;
    const decision = detail?.open_decisions?.find((request) => request.id === decisionId && request.state === "open");
    if (!detail || !sameIssue(issues.selectedIssue, detail.item.issue) || !decision || !decision.options.some((choice) => choice.id === option)) return Promise.resolve();
    await this.runIssueCommand({ type: "answer_issue_decision", decision_id: decisionId, option, ...(note ? { note } : {}), ...(criteria ? { criteria } : {}) }, "decision");
  }

  interveneIssue(action: IssueInterventionName, message?: string, confirm = false): Promise<IssueCommandOutcome> {
    const issues = this.store.getKernel().issues;
    const detail = !issues.detailStale && issues.detail?.status === "ready" ? issues.detail : null;
    if (!detail || !sameIssue(issues.selectedIssue, detail.item.issue) || !detail.actions?.some((item) => item.command === action && item.enabled)) return Promise.resolve("unavailable");
    const common = { issue: detail.item.issue, command_id: crypto.randomUUID() };
    if (action === "steer_issue") {
      if (!message?.trim()) return Promise.resolve("unavailable");
      return this.runIssueCommand({ type: action, ...common, message }, "intervention");
    }
    if (action === "cancel_issue_work") {
      if (!confirm) return Promise.resolve("cancelled");
      return this.runIssueCommand({ type: action, ...common, confirm }, "intervention");
    }
    return this.runIssueCommand({ type: action, ...common }, "intervention");
  }

  confirmCommentRequest(commentId: string): Promise<IssueCommandOutcome> {
    const issues = this.store.getKernel().issues;
    const detail = !issues.detailStale && issues.detail?.status === "ready" ? issues.detail : null;
    if (!detail || !sameIssue(issues.selectedIssue, detail.item.issue) ||
      !detail.comment_requests?.some((record) => record.comment_id === commentId && record.status === "pending")) {
      return Promise.resolve("unavailable");
    }
    return this.runIssueCommand({ type: "apply_issue_comment_request", issue: detail.item.issue, comment_id: commentId }, "intervention");
  }

  async readIssueConversation(): Promise<IssueConversationTarget | null> {
    const selected = this.store.getKernel().issues.selectedIssue;
    const generation = this.generation;
    if (!selected || !this.canRead("issues")) return null;
    await this.refreshIssueDetail();
    const issues = this.store.getKernel().issues;
    if (generation !== this.generation || issues.detailStale || !sameIssue(issues.selectedIssue, selected) || issues.detail?.status !== "ready") return null;
    return issues.detail.conversation ?? null;
  }

  handleEvent(params: unknown): void {
    const event = (params as { event?: KernelEvent } | undefined)?.event;
    if (!event || this.store.getKernel().phase !== "attached") return;
    this.eventCounts.set(event.type, (this.eventCounts.get(event.type) ?? 0) + 1);
    if (event.type === "delegations") {
      // 위임이 끝나거나 멈추면 확인 목록도 바뀐다 (계정 다름, 사용량 멈춤).
      this.store.setKernel({ ...this.store.getKernel(), delegationsRevision: event.revision });
      this.scheduleAttentionRead();
      return;
    }
    if (["resync", "issue_decision", "issues", "planning", "parallel", "thread_activity", "auto_follow"].includes(event.type)
      || (event.type === "recorded" && /^(issue_|criterion_|task_|planning_|pr_creation_|turn_started$|turn_ended$|observed_turn_ended$)/.test(event.event.kind))) {
      this.scheduleAttentionRead();
    }
    if (event.type === "resync") {
      if (this.interests.has("overview")) void this.readOverview(false);
      if (this.interests.has("issues")) void this.refreshIssues();
      return;
    }
    if (event.type === "issue_decision") {
      this.applyIssueDecision(event.decision, event.revision);
      return;
    }
    if (event.type === "recorded") {
      const record = event.event;
      if (record.kind === "issue_binding_pause_completed") {
        if (typeof record.event_id !== "string" || !record.event_id || !isBindingPauseReceipt(record.receipt)
          || this.bindingPauseEvents.has(record.event_id)) return;
        this.bindingPauseEvents.add(record.event_id);
        if (this.bindingPauseEvents.size > 1_024) this.bindingPauseEvents.delete(this.bindingPauseEvents.values().next().value!);
        const current = this.store.getKernel().issues.automation;
        if (current?.status === "ready" && current.binding_id === record.receipt.binding_id) this.scheduleIssueRefresh();
        return;
      }
      if (record.kind === "criterion_evidence_recorded" || record.kind === "criterion_waived" || record.kind === "task_verification_finished") {
        this.schedulePlanningEvidenceRead();
      } else if (record.kind === "issue_decision_requested" || record.kind === "issue_decision_resolved") {
        this.applyIssueDecision(record.decision, record.revision);
      } else if (record.kind === "issue_decision_reminded") {
        this.applyIssueDecision(record.decision, record.revision, record.event_id);
      } else if (record.kind === "issue_decision_arbiter_finished") {
        void this.applyIssueArbiterFinished(record);
      } else if (record.kind === "issue_execution_progressed" || record.kind === "issue_integrated"
        || record.kind === "issue_closed" || record.kind === "issue_feedback_posted") {
        this.refreshIssueFromRecord(record.issue, record.revision);
      } else if (["issue_held", "issue_released", "issue_work_permit_revoked", "issue_work_submitted", "issue_work_permit_granted", "issue_automation_mode_changed"].includes(record.kind)) {
        this.scheduleIssueRefresh();
      }
      return;
    }
    if (event.type === "issues") {
      if (this.canRead("issues")) {
        const { type: _type, ...state } = event;
        this.applyIssueAutomation({ ...state, type: "issue_automation" });
      }
      return;
    }
    if (this.interests.has("overview")) {
      if (event.type === "planning") {
        // Native planning 알림에는 증거 metadata가 없다. 큐와 증거는 query에서
        // 함께 수락하고, metadata 없는 구 Gateway의 query 응답과 구분한다.
        if (event.task_evidence == null) {
          this.schedulePlanningEvidenceRead();
          return;
        }
        this.planningEvidenceRequest += 1;
      }
      this.applyOverview(event);
    }
  }

  private applyIssueDecision(decision: IssueDecisionFactRecord, revision: number, reminderId?: string): void {
    const view = this.store.getKernel();
    if ((!this.interests.has("issues") && !this.interests.has("issue_attention")) || !this.wanted || !view.kernel ||
      !isRecord(decision) || typeof decision.decision_id !== "string" || !isRecord(decision.subject) ||
      !isIssueReference(decision.subject.issue) || !isRevision(revision)) return;
    if (reminderId !== undefined && (typeof reminderId !== "string" || !reminderId
      || this.decisionReminders.has(reminderId) || decision.state !== "open")) return;
    if (decision.state === "open" && this.resolvedDecisions.has(decision.decision_id)) return;
    const previous = this.decisionRevisions.get(decision.decision_id);
    if (previous !== undefined && previous >= revision) return;
    this.decisionRevisions.set(decision.decision_id, revision);
    if (reminderId) this.decisionReminders.add(reminderId);
    if (decision.state !== "open") this.resolvedDecisions.add(decision.decision_id);
    const attention = view.issueAttention.filter((item) => item.decisionId !== decision.decision_id);
    if (decision.state === "open") {
      const known = view.issueAttention.find((item) => item.decisionId === decision.decision_id);
      const target = known ?? { workspace: this.wanted, kernel: view.kernel, decisionId: decision.decision_id, issue: decision.subject.issue };
      attention.push(reminderId ? { ...target, reminderId } : target);
    }
    this.store.setKernel({ ...view, issueAttention: attention.slice(-64),
      issueArbiterNotices: decision.state === "open" ? view.issueArbiterNotices : view.issueArbiterNotices.filter((notice) =>
        notice.decisionId !== decision.decision_id || notice.arbiter?.outcome !== "waiting") });
    this.scheduleIssueRefresh();
  }

  private async applyIssueArbiterFinished(event: IssueArbiterFinishedRecord): Promise<void> {
    const view = this.store.getKernel();
    const decision = event.decision;
    if ((!this.interests.has("issues") && !this.interests.has("issue_attention")) || !this.wanted || !view.kernel
      || typeof event.event_id !== "string" || !event.event_id || !isRevision(event.revision)
      || this.arbiterEvents.has(event.event_id) || this.pendingArbiterEvents.has(event.event_id)
      || !isRecord(event.outcome) || !["applied", "waiting", "superseded", "discarded"].includes(event.outcome.kind)
      || (event.outcome.kind === "waiting" && !isIssueArbiterWaitReason(event.outcome.reason))
      || !isRecord(decision) || typeof decision.decision_id !== "string" || !decision.decision_id
      || !isRecord(decision.basis) || !isRecord(decision.subject) || !isIssueReference(decision.subject.issue)
      || !this.matchesIssueRepository(decision.subject.issue, true)) return;
    const id = decision.decision_id;
    const token = Symbol(event.event_id);
    const generation = this.generation;
    const workspace = this.wanted;
    const kernel = view.kernel;
    this.pendingArbiterEvents.set(event.event_id, token);
    const knownRevision = this.arbiterNoticeRevisions.get(id) ?? 0;
    this.arbiterNoticeRevisions.set(id, Math.max(event.revision, knownRevision));
    if (event.revision >= knownRevision) {
      const notices = view.issueArbiterNotices.filter((notice) => notice.decisionId !== id || notice.arbiter?.outcome !== "waiting");
      if (notices.length !== view.issueArbiterNotices.length) this.store.setKernel({ ...view, issueArbiterNotices: notices });
    }
    // Finished revision is a catalog revision, unlike execution-journal records.
    if (this.canRead("issues")) this.latestIssueRevision = Math.max(this.latestIssueRevision, event.revision,
      knownRevision, this.decisionRevisions.get(id) ?? 0);
    this.refreshIssueFromRecord(decision.subject.issue, event.revision);
    const current = () => generation === this.generation && this.wanted === workspace
      && (this.interests.has("issues") || this.interests.has("issue_attention"))
      && this.store.getKernel().phase === "attached" && this.store.getKernel().kernel === kernel;
    try {
      for (let attempt = 0; attempt < 2 && current(); attempt++) {
        // Background 관심도 같은 현재성 검사를 거친다. 이 조회는 선택한 상세나 초안을 바꾸지 않는다.
        const detail = await this.client.request<unknown>(KERNEL_METHOD.query, { query: { type: "issue", issue: decision.subject.issue } });
        if (!current() || !isIssueDetailAnswer(detail) || detail.status === "unavailable") return;
        if (detail.status === "ready" && !sameIssue(detail.item.issue, decision.subject.issue)) return;
        if (detail.revision < Math.max(event.revision, this.latestIssueRevision, this.decisionRevisions.get(id) ?? 0)) continue;
        this.arbiterEvents.add(event.event_id);
        if (this.canRead("issues")) this.noteIssueRevision(detail.revision);
        else this.latestIssueRevision = Math.max(this.latestIssueRevision, detail.revision);
        if (detail.status === "ready") this.rememberResolvedIssueDecisions(detail);
        if (event.revision < (this.arbiterNoticeRevisions.get(id) ?? 0)
          || event.revision < (this.decisionRevisions.get(id) ?? 0)) return;
        const outcome = currentIssueArbiterNotice(event, detail);
        if (!outcome || (outcome === "waiting" && this.resolvedDecisions.has(id))) return;
        const latest = this.store.getKernel();
        this.store.setKernel({ ...latest, issueArbiterNotices: [...latest.issueArbiterNotices.filter((notice) => notice.decisionId !== id), {
          workspace, kernel, decisionId: id, issue: decision.subject.issue, arbiter: { eventId: event.event_id, outcome },
        }].slice(-64) });
        return;
      }
    } catch {
      // 현재 상태를 확인하지 못한 이벤트는 재전달 때 다시 읽을 수 있다. 성공으로 합성하지 않는다.
    } finally {
      if (this.pendingArbiterEvents.get(event.event_id) === token) this.pendingArbiterEvents.delete(event.event_id);
    }
  }

  private rememberResolvedIssueDecisions(detail: Extract<IssueDetailAnswer, { status: "ready" }>): void {
    for (const entry of detail.decision_history ?? []) {
      if (entry.decision.state !== "open") this.resolvedDecisions.add(entry.decision.decision_id);
    }
    const waiting = new Set((detail.open_decisions ?? []).filter((entry) => entry.arbiter_wait).map((entry) => entry.id));
    const view = this.store.getKernel();
    const attention = view.issueAttention.filter((entry) => !this.resolvedDecisions.has(entry.decisionId));
    const notices = view.issueArbiterNotices.filter((entry) => entry.arbiter?.outcome !== "waiting"
      || (!this.resolvedDecisions.has(entry.decisionId) && (!sameIssue(entry.issue, detail.item.issue)
        || detail.revision < (this.arbiterNoticeRevisions.get(entry.decisionId) ?? 0) || waiting.has(entry.decisionId))));
    if (attention.length !== view.issueAttention.length || notices.length !== view.issueArbiterNotices.length) {
      this.store.setKernel({ ...view, issueAttention: attention, issueArbiterNotices: notices });
    }
  }

  /** 이벤트는 읽기 요청만 무효화한다. journal revision을 catalog revision과 비교하지 않는다. */
  private refreshIssueFromRecord(issue: IssueEventReference, revision: number): void {
    if (!this.canRead("issues") || !isIssueReference(issue) || !isRevision(revision) || !this.matchesIssueRepository(issue)) return;
    const issues = this.store.getKernel().issues;
    // 이벤트 전의 진행 중 응답은 같은 catalog 판이어도 새 표시를 덮을 수 없다.
    this.issueStateRequest += 1;
    this.issuePageRequest += 1;
    this.issueDetailRequest += 1;
    this.activeIssuePage = null;
    this.activeIssueDetail = null;
    this.updateIssues({
      ...(issues.selectedIssue === null ? {} : { detail: null, detailStale: true }),
      stale: issues.page !== null, canGoBack: false,
    });
    this.scheduleIssueRefresh();
  }

  private matchesIssueRepository(issue: IssueEventReference, verifyUnobservedWorkspaceByQuery = false): boolean {
    const issues = this.store.getKernel().issues;
    const expected = (issues.automation?.status === "ready" ? issues.automation.binding : null)
      ?? issues.selectedIssue ?? (issues.page?.status === "ready" ? issues.page.items[0]?.issue : null);
    return expected ? issue.provider === expected.provider && issue.server_id === expected.server_id
      && issue.repository_id === expected.repository_id && issue.project_scope.workspace_dir === expected.project_scope.workspace_dir
      // A linked worktree attaches to its primary checkout. Until a binding is known, only the attached kernel's query can verify that alias.
      : verifyUnobservedWorkspaceByQuery || issue.project_scope.workspace_dir === this.wanted;
  }

  private scheduleIssueRefresh(): void {
    if (!this.canRead("issues") || this.scheduledIssueRefresh) return;
    this.scheduledIssueRefresh = true;
    const generation = this.generation;
    queueMicrotask(() => {
      this.scheduledIssueRefresh = false;
      if (generation === this.generation && this.canRead("issues")) void this.refreshIssues();
    });
  }

  private invalidatePlanningEvidence(): void {
    this.planningEvidenceRequest += 1;
    this.scheduledEvidenceRefresh = null;
    this.store.setKernel({ ...this.store.getKernel(), planningEvidenceFreshness: "stale" });
  }

  private schedulePlanningEvidenceRead(): void {
    if (!this.canRead("overview")) return;
    // 이미 resolve된 query의 continuation도 예약된 읽기보다 먼저 실행될 수 있다.
    // 영수증은 합치지 않고, 여기서 즉시 이전 planning 응답과 실패를 무효화한다.
    this.planningEvidenceRequest += 1;
    this.eventCounts.set("planning", (this.eventCounts.get("planning") ?? 0) + 1);
    this.store.setKernel({ ...this.store.getKernel(), planningEvidenceFreshness: "refreshing" });
    if (this.scheduledEvidenceRefresh !== null) return;
    const scheduled = { generation: this.generation, interest: this.overviewGeneration };
    this.scheduledEvidenceRefresh = scheduled;
    queueMicrotask(() => {
      if (this.scheduledEvidenceRefresh !== scheduled) return;
      this.scheduledEvidenceRefresh = null;
      if (this.overviewScopeCurrent(scheduled.generation, scheduled.interest)) void this.readOverview(false);
    });
  }

  private async attach(): Promise<void> {
    const workspace = this.wanted;
    if (workspace === null) return;
    if (!this.connected) {
      this.store.setKernel({ ...EMPTY_KERNEL_VIEW, workspace, message: "Gateway 연결을 기다립니다.", issues: this.store.getKernel().issues });
      return;
    }
    const generation = ++this.generation;
    const previous = this.store.getKernel();
    this.store.setKernel({ ...previous, phase: "attaching", workspace, message: null, planningEvidenceFreshness: "stale" });
    let attached: AttachResponse;
    try {
      attached = await this.client.request<AttachResponse>(KERNEL_METHOD.attach, { workspace, client_name: CLIENT_NAME });
    } catch (error) {
      if (generation === this.generation) {
        this.store.setKernel({ ...EMPTY_KERNEL_VIEW, phase: "failed", workspace, message: failureMessage(error), issues: this.store.getKernel().issues });
      }
      return;
    }
    if (generation !== this.generation) return;
    const kept = previous.kernel === attached.kernel ? this.store.getKernel()
      : { ...EMPTY_KERNEL_VIEW, issues: this.disconnectedKernel === attached.kernel ? this.store.getKernel().issues : EMPTY_KERNEL_ISSUES };
    this.store.setKernel({ ...kept, phase: "attached", workspace, kernel: attached.kernel, message: null });
    this.syncTaskVerificationRequests();
    this.syncTaskCriterionWaiverRequests();
    this.restoreUncertainIssueOutcome();
    this.scheduleAttentionRead();
    await Promise.all([
      this.interests.has("overview") ? this.readOverview(true) : Promise.resolve(),
      this.interests.has("issues") ? this.refreshIssues() : Promise.resolve(),
    ]);
  }

  private rememberUncertainIssueOutcome(notice: string): void {
    const kernel = this.store.getKernel().kernel;
    if (this.wanted && kernel) this.uncertainIssueOutcome = { workspace: this.wanted, kernel, notice };
  }

  private restoreUncertainIssueOutcome(): void {
    const outcome = this.uncertainIssueOutcome;
    if (!outcome) return;
    if (outcome.workspace !== this.wanted || outcome.kernel !== this.store.getKernel().kernel) {
      this.uncertainIssueOutcome = null;
      return;
    }
    this.updateIssues({ notice: outcome.notice });
  }

  private canRead(interest: KernelInterest): boolean {
    return this.connected && this.wanted !== null && this.interests.has(interest) && this.store.getKernel().phase === "attached";
  }

  private overviewScopeCurrent(generation: number, interest: number): boolean {
    return this.canRead("overview") && generation === this.generation && interest === this.overviewGeneration;
  }

  private overviewCurrent(generation: number, interest: number, request: number): boolean {
    return this.overviewScopeCurrent(generation, interest) && request === this.overviewRequest;
  }

  private overviewRefreshCurrent(generation: number, interest: number, refresh: number): boolean {
    return this.overviewScopeCurrent(generation, interest) && refresh === this.overviewRefreshRequest;
  }

  private scheduleAttentionRead(): void {
    if (!this.canRead("issue_attention")) return;
    ++this.attentionRequest;
    if (this.attentionRead?.generation === this.generation) {
      this.attentionRead.dirty = true;
      return;
    }
    const pending = { generation: this.generation, dirty: false };
    this.attentionRead = pending;
    queueMicrotask(() => {
      if (this.attentionRead !== pending || pending.generation !== this.generation) return;
      // Events before dispatch are covered by this read; events while it is in
      // flight invalidate its response and request exactly one successor read.
      pending.dirty = false;
      void this.readAttention().finally(() => {
        if (this.attentionRead !== pending) return;
        this.attentionRead = null;
        if (pending.dirty) this.scheduleAttentionRead();
      });
    });
  }

  private async readAttention(): Promise<void> {
    if (!this.canRead("issue_attention")) return;
    const generation = this.generation;
    const request = this.attentionRequest;
    const current = () => this.canRead("issue_attention") && generation === this.generation && request === this.attentionRequest;
    try {
      const result = await this.client.request<Extract<KernelQueryAnswer, { type: "attention" }>>(KERNEL_METHOD.query, { query: { type: "attention" } });
      if (!current()) return;
      if (result.type !== "attention" || !Array.isArray(result.items)) throw new Error("invalid attention response");
      this.store.setKernel({ ...this.store.getKernel(), attentionItems: result.items, attentionFailed: false });
    } catch {
      if (current()) this.store.setKernel({ ...this.store.getKernel(), attentionItems: null, attentionFailed: true });
    }
  }

  private async readOverview(refreshPlanning: boolean): Promise<void> {
    if (!this.canRead("overview")) return;
    const generation = this.generation;
    const interest = this.overviewGeneration;
    const request = ++this.overviewRequest;
    const planningRequest = ++this.planningEvidenceRequest;
    const refresh = refreshPlanning ? ++this.overviewRefreshRequest : null;
    this.scheduledEvidenceRefresh = null;
    this.store.setKernel({ ...this.store.getKernel(), message: null, planningEvidenceFreshness: "refreshing" });
    try {
      await Promise.all(KERNEL_VIEW_QUERIES.map(async (type) => {
        const seen = this.eventCounts.get(type) ?? 0;
        const current = () => this.overviewScopeCurrent(generation, interest)
          && (this.eventCounts.get(type) ?? 0) === seen
          // 병렬 제어의 상태 읽기는 planning query를 취소하지 않는다.
          && (type === "planning" ? planningRequest === this.planningEvidenceRequest : request === this.overviewRequest);
        try {
          const event = await this.client.request<KernelViewAnswer>(KERNEL_METHOD.query, { query: { type } });
          if (current()) this.applyOverview(event);
        } catch (error) {
          if (current()) {
            const view = this.store.getKernel();
            this.store.setKernel({
              ...view,
              planningEvidenceFreshness: type === "planning" ? "stale" : view.planningEvidenceFreshness,
              message: `커널 상태를 읽지 못했습니다: ${failureMessage(error)}`,
            });
          }
          throw error;
        }
      }));
      if (refresh !== null) await this.refreshPlanningForOverview(generation, interest, refresh);
    } catch {
      // 각 query가 자기 응답 token으로 실패를 처리한다. 다른 조회의 실패가
      // 이미 수락한 planning의 현재성을 덮거나 늦은 실패를 되살리지 않는다.
    }
  }

  private async refreshPlanningForOverview(generation: number, interest: number, refresh: number): Promise<void> {
    if (!this.overviewRefreshCurrent(generation, interest, refresh)) return;
    try {
      await sendKernelCommand(this.client, { type: "refresh_planning" });
    } catch (error) {
      // 명령 실패는 같은 관심 영역의 resync 조회가 끝났더라도 해당 새로 고침에 남긴다.
      if (this.overviewRefreshCurrent(generation, interest, refresh)) {
        this.store.setKernel({ ...this.store.getKernel(), message: `커널 상태를 읽지 못했습니다: ${failureMessage(error)}` });
      }
    }
  }

  private invalidateIssues(): void {
    this.issuesGeneration += 1;
    this.issueStateRequest += 1;
    this.issuePageRequest += 1;
    this.issueDetailRequest += 1;
    this.issuePolicyRequest += 1;
    this.policyKnownRevision = -1;
    this.scheduledPolicyRefresh = null;
    this.issueCommandRequest += 1;
    this.activeIssuePage = null;
    this.activeIssueDetail = null;
    this.detailKnownRevision = 0;
    this.latestIssueRevision = 0;
    this.currentIssueCursor = null;
    this.previousIssueCursors = [];
    this.issueStateError = null;
    this.issuePageError = null;
    this.issueCommandError = null;
    this.updateIssues({ ...EMPTY_KERNEL_ISSUES, commandPending: this.sentIntervention ? "intervention" : null });
  }

  private issueToken(request: number): IssueRequestToken {
    return { connection: this.generation, interest: this.issuesGeneration, request };
  }

  private issueCurrent(token: IssueRequestToken, request: number): boolean {
    return this.canRead("issues") && token.connection === this.generation && token.interest === this.issuesGeneration && token.request === request;
  }

  private updateIssues(update: Partial<KernelIssuesView>): void {
    const view = this.store.getKernel();
    this.store.setKernel({
      ...view,
      issues: { ...view.issues, ...update, error: this.issueCommandError ?? this.issuePageError ?? this.issueStateError },
    });
  }

  private async readIssueAutomation(): Promise<void> {
    const token = this.issueToken(++this.issueStateRequest);
    const seen = this.eventCounts.get("issues") ?? 0;
    this.issueStateError = null;
    this.updateIssues({});
    try {
      const state = await this.client.request<IssueAutomationAnswer>(KERNEL_METHOD.query, { query: { type: "issue_automation" } });
      if (this.issueCurrent(token, this.issueStateRequest) && (this.eventCounts.get("issues") ?? 0) === seen) {
        this.applyIssueAutomation(state);
      }
    } catch (error) {
      if (this.issueCurrent(token, this.issueStateRequest) && (this.eventCounts.get("issues") ?? 0) === seen) {
        this.issueStateError = `이슈 수집 상태를 읽지 못했습니다: ${failureMessage(error)}`;
        this.updateIssues({});
      }
    }
  }

  private applyIssueAutomation(automation: IssueAutomationAnswer): void {
    if (!isRecord(automation) || !hasValidIssueAutonomy(automation) || !hasValidBindingPause(automation)) {
      this.issueStateError = "자율 수준 표시 계약을 읽을 수 없습니다. Gateway를 업데이트하거나 다시 시작해 주세요.";
      this.updateIssues({ automation: null });
      return;
    }
    const issues = this.store.getKernel().issues;
    if (automation.status === "ready" && issues.automation?.status === "ready" && automation.revision < issues.automation.revision) return;
    this.issueStateError = null;
    if (automation.status === "ready") this.noteIssueRevision(automation.revision);
    automation = preserveNewerBindingPause(automation, issues.automation);
    this.updateIssues({ automation });
    if (automation.status !== "ready") return;
    this.invalidateDetailAtRevision(automation.revision);
    const pageRevision = issues.page?.status === "ready" ? issues.page.revision : -1;
    if (automation.revision <= pageRevision) return;
    this.updateIssues({ stale: issues.page !== null, canGoBack: false });
    // 첫 페이지 요청은 최신 revision을 확인해 답을 고른다. 이전 커서의 요청은 즉시 대체한다.
    if (this.activeIssuePage?.after === null) return;
    void this.readIssuesPage(null, [], null);
  }

  private canNavigateIssues(): boolean {
    const issues = this.store.getKernel().issues;
    return this.canRead("issues") && !issues.loading && !issues.stale && issues.commandPending === null;
  }

  private async readIssuesPage(
    after: string | null,
    history: Array<string | null>,
    expectedRevision: number | null,
    retried = false,
  ): Promise<void> {
    if (!this.canRead("issues")) return;
    const token = this.issueToken(++this.issuePageRequest);
    const request = { token, after };
    this.activeIssuePage = request;
    this.issuePageError = null;
    this.updateIssues({ loading: true, ...(after === null && history.length === 0 ? { canGoBack: false } : {}) });
    let restart = false;
    try {
      const page = await this.client.request<unknown>(KERNEL_METHOD.query, { query: { type: "issues", after, limit: ISSUE_PAGE_SIZE } });
      if (!this.issueCurrent(token, this.issuePageRequest)) return;
      if (!isIssuesPageAnswer(page) || !hasCoherentReport(page)) throw new Error("이슈 표시 계약을 읽을 수 없습니다. Gateway를 업데이트하거나 다시 시작해 주세요.");
      const outdated = page.status === "ready" && (page.revision < this.latestIssueRevision || (expectedRevision !== null && page.revision !== expectedRevision));
      if (page.status === "ready") {
        this.noteIssueRevision(page.revision);
        this.invalidateDetailAtRevision(page.revision);
      }
      if (outdated) {
        restart = true;
      } else {
        this.currentIssueCursor = page.status === "ready" ? after : null;
        this.previousIssueCursors = page.status === "ready" ? history : [];
        this.updateIssues({ page, pageNumber: this.previousIssueCursors.length + 1, canGoBack: this.previousIssueCursors.length > 0, stale: false });
      }
    } catch (error) {
      if (this.issueCurrent(token, this.issuePageRequest)) {
        this.issuePageError = `이슈 목록을 읽지 못했습니다: ${failureMessage(error)}`;
        this.updateIssues({ stale: this.store.getKernel().issues.page !== null, canGoBack: false });
      }
    } finally {
      if (this.issueCurrent(token, this.issuePageRequest)) {
        this.activeIssuePage = null;
        this.updateIssues({ loading: false });
      }
    }
    if (restart && this.issueCurrent(token, this.issuePageRequest)) {
      this.updateIssues({ stale: this.store.getKernel().issues.page !== null, canGoBack: false });
      if (retried) {
        this.issuePageError = "이슈 목록이 조회 중 바뀌었습니다. 새로 고침을 누르세요.";
        this.updateIssues({});
      } else {
        await this.readIssuesPage(null, [], null, true);
      }
    }
  }

  private policyCurrent(token: IssueRequestToken, revision: number): boolean {
    return this.issueCurrent(token, this.issuePolicyRequest) && revision >= this.latestIssueRevision;
  }

  /** state/page/detail 중 먼저 도착한 새 판이 정책도 무효화한다. 이벤트가 나중에 와도 정책 판을 놓치지 않는다. */
  private noteIssueRevision(revision: number): void {
    this.latestIssueRevision = Math.max(this.latestIssueRevision, revision);
    if (this.latestIssueRevision <= this.policyKnownRevision) return;
    this.updateIssues({ policy: null, policyLoading: true, policyError: null });
    if (this.scheduledPolicyRefresh !== null) return;
    const scheduled = this.issueToken(this.issuePolicyRequest);
    this.scheduledPolicyRefresh = scheduled;
    // 같은 응답 묶음에서 관찰한 여러 판은 최신 판 하나의 조회로 합친다. 다른 I/O 완료를 기다리지 않는다.
    queueMicrotask(() => {
      if (this.scheduledPolicyRefresh !== scheduled) return;
      this.scheduledPolicyRefresh = null;
      if (!this.issueCurrent(scheduled, this.issuePolicyRequest)) return;
      if (this.latestIssueRevision > this.policyKnownRevision) void this.refreshIssueAutomationPolicy();
    });
  }

  private detailCurrent(token: IssueRequestToken, issue: IssueEventReference): boolean {
    return this.issueCurrent(token, this.issueDetailRequest) && sameIssue(this.store.getKernel().issues.selectedIssue, issue);
  }

  private invalidateDetailAtRevision(revision: number): void {
    const issues = this.store.getKernel().issues;
    if (issues.selectedIssue === null || revision <= this.detailKnownRevision) return;
    this.detailKnownRevision = revision;
    const detailRevision = issues.detail?.status === "ready" || issues.detail?.status === "not_found" ? issues.detail.revision : -1;
    if (detailRevision >= revision) return;
    this.updateIssues({ detail: null, detailStale: true });
    const pending = this.activeIssueDetail;
    // 진행 중인 요청은 응답의 catalog 판으로 검사한다. 이벤트마다 같은 요청을 겹치지 않는다.
    if (pending !== null && this.detailCurrent(pending.token, pending.issue)) return;
    void this.readIssueDetail(issues.selectedIssue);
  }

  private async readIssueDetail(issue: IssueEventReference, retried = false): Promise<void> {
    if (!this.canRead("issues") || !sameIssue(this.store.getKernel().issues.selectedIssue, issue)) return;
    const token = this.issueToken(++this.issueDetailRequest);
    this.activeIssueDetail = { token, issue };
    this.detailKnownRevision = this.latestIssueRevision;
    this.updateIssues({ detail: null, detailLoading: true, detailError: null, detailStale: true });
    let restart = false;
    try {
      const detail = await this.client.request<unknown>(KERNEL_METHOD.query, { query: { type: "issue", issue } });
      if (!this.detailCurrent(token, issue)) return;
      if (!isIssueDetailAnswer(detail) || (detail.status === "ready" && !sameIssue(detail.item.issue, issue))) {
        throw new Error("이슈 상세 표시 계약이나 저장소 좌표가 일치하지 않습니다. Gateway를 업데이트하거나 다시 시작해 주세요.");
      }
      if (detail.status !== "unavailable" && detail.revision < this.latestIssueRevision) {
        restart = true;
      } else {
        if (detail.status !== "unavailable") {
          this.noteIssueRevision(detail.revision);
          this.detailKnownRevision = Math.max(this.detailKnownRevision, detail.revision);
        }
        this.updateIssues({ detail, detailStale: false });
        if (detail.status === "ready") {
          // A delayed durable reminder cannot reopen a decision already resolved in a fresh query.
          this.rememberResolvedIssueDecisions(detail);
        }
        const page = this.store.getKernel().issues.page;
        if (detail.status !== "unavailable" && page?.status === "ready" && page.revision < detail.revision) {
          this.updateIssues({ stale: true, canGoBack: false });
          if (this.activeIssuePage?.after !== null) void this.readIssuesPage(null, [], null);
        }
      }
    } catch (error) {
      if (this.detailCurrent(token, issue)) {
        this.updateIssues({ detail: null, detailError: "이슈 상세를 읽지 못했습니다: " + failureMessage(error), detailStale: true });
      }
    } finally {
      if (this.detailCurrent(token, issue)) {
        this.activeIssueDetail = null;
        this.updateIssues({ detailLoading: false });
      }
    }
    if (restart && this.detailCurrent(token, issue)) {
      if (retried) {
        this.updateIssues({ detailError: "이슈 상세가 조회 중 바뀌었습니다. 새로 고침을 누르세요.", detailStale: true });
      } else {
        await this.readIssueDetail(issue, true);
      }
    }
  }

  private async runIssueCommand(command: KernelCommand, pending: IssueCommandPending): Promise<IssueCommandOutcome> {
    if (!this.canRead("issues") || this.store.getKernel().issues.commandPending !== null) return "unavailable";
    const submittedDetail = this.store.getKernel().issues.detail;
    const submittedDecision = command.type === "answer_issue_decision" && submittedDetail?.status === "ready"
      ? submittedDetail.open_decisions?.find((decision) => decision.id === command.decision_id) : undefined;
    const submittedComment = command.type === "apply_issue_comment_request" && submittedDetail?.status === "ready"
      ? submittedDetail.comment_requests?.find((record) => record.comment_id === command.comment_id) : undefined;
    let failureOutcome: IssueCommandOutcome = "failed";
    const token = this.issueToken(++this.issueCommandRequest);
    // 보낸 개입은 패널을 닫았다 열어도 살아 있다. 거절을 보낸 것으로 보면 쓰던 글을 잃는다.
    const live = () => this.sentIntervention === token || this.issueCurrent(token, this.issueCommandRequest);
    this.uncertainIssueOutcome = null;
    this.issueCommandError = null;
    this.updateIssues({ commandPending: pending, notice: null });
    try {
      const automation = this.store.getKernel().issues.automation;
      const needsConfirmation = command.type === "set_issue_automation_mode" && command.mode === "observe"
        && (automation?.status !== "ready" || automation.mode !== "observe");
      let confirmation: IssueConfirmationResponse | undefined;
      let response: CommandResponse;
      if (command.type === "apply_issue_comment_request") {
        if (!this.confirmations.confirmIssueCommentRequest || !this.wanted) throw new Error("이 창에서는 시스템 확인을 열 수 없습니다.");
        confirmation = await this.confirmations.confirmIssueCommentRequest({
          workspace: this.wanted, issue: command.issue, commentId: command.comment_id, key: crypto.randomUUID(),
        });
      } else if (command.type === "answer_issue_decision") {
        if (!this.confirmations.confirmIssueDecision || !this.wanted) throw new Error("이 창에서는 시스템 확인을 열 수 없습니다.");
        confirmation = await this.confirmations.confirmIssueDecision({ workspace: this.wanted, decisionId: command.decision_id, option: command.option, note: command.note, criteria: command.criteria, key: crypto.randomUUID() });
      } else if (command.type === "set_issue_binding_paused" && !command.paused) {
        if (!this.confirmations.confirmIssueBindingResume || !this.wanted) throw new Error("이 창에서는 시스템 확인을 열 수 없습니다.");
        confirmation = await this.confirmations.confirmIssueBindingResume({ workspace: this.wanted, commandId: command.command_id,
          bindingId: command.binding_id, expectedRevision: command.expected_revision, key: crypto.randomUUID() });
      } else if (command.type === "set_issue_autonomy") {
        const autonomy = automation?.status === "ready" ? automation.autonomy : null;
        const choice = autonomy?.status === "ready" ? autonomy.choices.find((item) => item.level === command.level && item.enabled) : null;
        if (!choice) throw new Error("현재 정책에서 선택할 수 없는 자율 수준입니다.");
        if (choice.requires_confirmation) {
          if (!this.confirmations.confirmIssueAutonomy || !this.wanted) throw new Error("이 창에서는 시스템 확인을 열 수 없습니다.");
          confirmation = await this.confirmations.confirmIssueAutonomy({ workspace: this.wanted, level: command.level, commandId: command.command_id, key: crypto.randomUUID() });
        }
      } else if (needsConfirmation && command.type === "set_issue_automation_mode") {
        if (!this.confirmIssueAutomationMode || !this.wanted) throw new Error("이 창에서는 시스템 확인을 열 수 없습니다.");
        confirmation = await this.confirmIssueAutomationMode({ workspace: this.wanted, mode: command.mode, key: crypto.randomUUID() });
      }
      if (confirmation) {
        if (!this.issueCurrent(token, this.issueCommandRequest)) return "unavailable";
        if (confirmation.cancelled) return "cancelled";
        if ("outcome" in confirmation) {
          // 일반 읽기만 시작한다. 확인 요청이나 새 key의 명령을 자동으로 다시 보내지 않는다.
          const refresh = this.refreshIssues();
          this.issueCommandError = "승인한 요청의 처리 결과를 확인하지 못했습니다. 명령을 다시 보내기 전에 현재 상태를 확인해 주세요.";
          this.rememberUncertainIssueOutcome(this.issueCommandError);
          this.updateIssues({});
          await refresh;
          return "unknown";
        }
        response = confirmation.response;
      } else {
        if (pending === "intervention") this.sentIntervention = token;
        response = await sendKernelCommand(this.client, command);
      }
      if (!live()) return "unavailable";
      if (response.rejection) {
        failureOutcome = "rejected";
        throw new Error(response.rejection.reason === "issue_automation_off"
          ? "이슈 수집이 꺼져 있습니다. 관찰로 바꾼 뒤 다시 동기화하세요."
          : `커널이 요청을 거절했습니다: ${response.rejection.message}`);
      }
      if (response.failure) throw new Error(response.failure);
      if (!response.processed) throw new Error("커널이 요청을 처리하지 못했습니다. 새로 고침으로 상태를 확인하세요.");
      const resolved = response.result?.type === "issue_decision_resolved" ? response.result : null;
      if (submittedDecision && submittedDetail?.status === "ready" && resolved
        && typeof resolved.changed === "boolean" && isRevision(resolved.catalog_revision)
        && resolved.catalog_revision >= submittedDetail.revision && isRecord(resolved.decision)
        && resolved.decision.decision_id === submittedDecision.id
        && resolved.decision.kind === submittedDecision.kind && resolved.decision.gate === submittedDecision.gate
        && isRecord(resolved.decision.subject) && isIssueReference(resolved.decision.subject.issue)
        && sameIssue(resolved.decision.subject.issue, submittedDecision.subject.issue)
        && isNamedValue(resolved.decision.state, ["answered", "superseded", "expired", "withdrawn"])
        && (resolved.outcome === "already_resolved"
          || (resolved.outcome === "answered" && resolved.decision.state === "answered")
          || (resolved.outcome === "superseded" && resolved.decision.state === "superseded"))) {
        // The utility's successful receipt can precede the subscribed event and detail reply.
        // Remember its terminal state now, without scheduling a second overlapping refresh.
        const id = submittedDecision.id;
        this.resolvedDecisions.add(id);
        this.decisionRevisions.set(id, Math.max(this.decisionRevisions.get(id) ?? 0, resolved.catalog_revision));
        const view = this.store.getKernel();
        this.store.setKernel({ ...view, issueAttention: view.issueAttention.filter((entry) => entry.decisionId !== id),
          issueArbiterNotices: view.issueArbiterNotices.filter((entry) => entry.decisionId !== id || entry.arbiter?.outcome !== "waiting") });
      }
      const receipt = response.result?.type === "issue_intervened" ? response.result.receipt : null;
      const unknownComment = command.type === "apply_issue_comment_request" && (
        !receipt || !submittedComment || !sameIssue(receipt.issue, command.issue)
        || receipt.action !== `${submittedComment.kind}_issue` || !receipt.command_id
      );
      const unknownIntervention = unknownComment || (command.type !== "apply_issue_comment_request" && pending === "intervention" && (
        !receipt || !("command_id" in command) || receipt.command_id !== command.command_id
        || !("issue" in command) || !sameIssue(receipt.issue, command.issue) || receipt.action !== command.type
        || receipt.delivery === "unknown"
        || (command.type === "steer_issue" && receipt.delivery !== "queued" && receipt.delivery !== "sent")
      ));
      const pauseNotice = command.type === "set_issue_binding_paused"
        ? bindingPauseRequestNotice(response.result?.type === "issue_binding_pause_requested" ? response.result.command : undefined, command) : null;
      const quotaNotice = response.result?.type === "issue_account_quota_retry_requested"
        ? response.result.accepted ? "한도 재확인을 요청했습니다." : "한도 상태가 바뀌었습니다. 현재 상태를 확인해 주세요."
        : null;
      const notice = quotaNotice ?? pauseNotice?.notice ?? (unknownIntervention
        ? command.type === "steer_issue"
          ? "추가 지시의 전달 결과를 확인하지 못했습니다. 같은 지시를 자동으로 다시 보내지 않습니다. 작업 상태를 확인해 주세요."
          : "요청의 처리 결과를 확인하지 못했습니다. 같은 요청을 자동으로 다시 보내지 않습니다. 현재 상태를 확인해 주세요."
        : receipt?.delivery === "queued" ? "추가 지시를 저장했습니다. 작업자가 시작할 때 전달합니다."
          : receipt?.delivery === "sent" ? "실행 중인 작업자에게 추가 지시를 전달했습니다."
            : response.result?.type === "issue_decision_resolved" && response.result.outcome === "superseded"
              ? "판정 기준이 바뀌어 이전 결정에 답하지 않았습니다. 현재 결정을 확인해 주세요."
              : ISSUE_DONE_NOTICE);
      if (unknownIntervention || pauseNotice?.known === false) this.rememberUncertainIssueOutcome(notice);
      await this.refreshIssues();
      if (!live()) return "unavailable";
      this.updateIssues({ notice });
      return unknownIntervention || pauseNotice?.known === false ? "unknown" : "succeeded";
    } catch (error) {
      if (live()) {
        // 정책·결정·control이 확인 창 동안 바뀌었을 수 있다. 읽기만 다시 하고 명령은 재전송하지 않는다.
        const refresh = pending === "binding_pause" || pending === "autonomy" || pending === "decision" || pending === "intervention" || pending === "quota"
          ? this.refreshIssues() : Promise.resolve();
        this.issueCommandError = `이슈 요청을 완료하지 못했습니다: ${failureMessage(error)}`;
        this.updateIssues({});
        await refresh;
      }
      return failureOutcome;
    } finally {
      if (live()) this.updateIssues({ commandPending: null });
      if (this.sentIntervention === token) this.sentIntervention = null;
    }
  }

  private applyOverview(event: KernelEvent): void {
    const view = this.store.getKernel();
    switch (event.type) {
      case "thread_activity":
        this.store.setKernel({ ...view, threads: event.threads });
        break;
      case "auto_follow":
        this.store.setKernel({ ...view, autoFollow: { max_turns: event.max_turns, paused: event.paused } });
        break;
      case "planning": {
        const { type: _type, ...planning } = event;
        if (!hasValidPlanningEvidence(planning)) {
          planning.task_evidence = { unavailable: "invalid", tasks: [], truncated: false };
        }
        this.store.setKernel({ ...view, planning, planningEvidenceFreshness: "current" });
        break;
      }
      case "parallel": {
        const { type: _type, ...parallel } = event;
        this.store.setKernel({ ...view, parallel, parallelControl: { ...view.parallelControl, uncertain: false, error: null } });
        break;
      }
      default:
        break;
    }
  }
}
