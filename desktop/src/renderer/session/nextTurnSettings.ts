import { hostText } from "./hostText";
import { t } from "../../shared/i18n";
import type { CollaborationMode } from "../../shared/protocol/generated/CollaborationMode";
import type { ModeKind } from "../../shared/protocol/generated/ModeKind";
import type { AskForApproval } from "../../shared/protocol/generated/v2/AskForApproval";
import type { ModelListParams } from "../../shared/protocol/generated/v2/ModelListParams";
import type { SandboxPolicy } from "../../shared/protocol/generated/v2/SandboxPolicy";

/** 사용자가 고를 수 있는 값이다. 좁은 권한부터 넓은 권한 순서이다. */
export const APPROVAL_CHOICES = ["untrusted", "on-request", "never"] as const;
type ApprovalChoice = typeof APPROVAL_CHOICES[number];
export const SANDBOX_CHOICES = ["readOnly", "workspaceWrite", "dangerFullAccess"] as const;
export type SandboxChoice = typeof SANDBOX_CHOICES[number];
export const MODE_CHOICES = ["default", "plan"] as const satisfies readonly ModeKind[];
/**
 * 서버가 확인한 승인·sandbox 정책과 일하는 방식이다. null 은 값을 모른다(미확인)는 뜻이다. 계획 모드(`plan`)는 대화에 남는다: 다른 앱이
 * 켠 것도 끌 때까지 이어지고, 모델에게 말로 부탁해도 꺼지지 않는다.
 */
export interface ThreadPolicy { approvalPolicy: AskForApproval | null; sandbox: SandboxPolicy | null; mode: ModeKind | null }
interface PolicyDraft { approvalPolicy: ApprovalChoice | null; sandbox: SandboxChoice | null; mode: ModeKind | null; widerConfirmed: boolean }
/** 서버가 준 정책이다. 모양은 읽을 때 확인한다. */
interface ObservedPolicy { approvalPolicy?: unknown; sandbox?: unknown; collaborationMode?: unknown }
// 고른 sandbox 는 Codex 의 기본 모드 값으로 보낸다. 네트워크와 추가 쓰기 폴더는 열지 않는다.
const SANDBOX_PARAMS: Record<SandboxChoice, SandboxPolicy> = {
  readOnly: { type: "readOnly", networkAccess: false },
  workspaceWrite: { type: "workspaceWrite", writableRoots: [], networkAccess: false, excludeTmpdirEnvVar: false, excludeSlashTmp: false },
  dangerFullAccess: { type: "dangerFullAccess" },
};
/**
 * 지금의 sandbox 와 똑같은 선택지이다. 네트워크, 추가 쓰기 폴더, 임시 폴더 중 하나라도 다르면 null 이다. 그때 같은 종류를 고르는
 * 것은 "그대로 두기"가 아니라 기본 제한값으로 바꾸기이다.
 */
export function matchingSandboxChoice(current: SandboxPolicy | null): SandboxChoice | null {
  const choice = SANDBOX_CHOICES.find((value) => value === current?.type);
  if (!current || !choice) return null;
  const values = current as unknown as Record<string, unknown>;
  return Object.entries(SANDBOX_PARAMS[choice]).every(([field, value]) => JSON.stringify(values[field]) === JSON.stringify(value)) ? choice : null;
}
const rank = (choices: readonly string[], value: unknown): number => typeof value === "string" ? choices.indexOf(value) : -1;
const UNKNOWN_POLICY: ThreadPolicy = { approvalPolicy: null, sandbox: null, mode: null };
const NO_POLICY_DRAFT: PolicyDraft = { approvalPolicy: null, sandbox: null, mode: null, widerConfirmed: false };

/** 아직 없는 스레드이다. 새 스레드 화면이 첫 메시지의 설정을 여기에 둔다. */
export const NEW_THREAD = "new-thread";
/** Claude host 의 목록에서 "터미널 설정"의 id 이다. 고르면 대화에 고정한 모델과 수준을 지운다. */
export const TERMINAL_SETTINGS = "terminal";

interface ModelChoice {
  isDefault: boolean;
  model: string;
  name: string;
  efforts: readonly { value: string; description: string }[];
  defaultEffort: string | null;
}
export interface ModelCatalog {
  phase: "offline" | "idle" | "loading" | "ready" | "failed";
  models: readonly ModelChoice[];
  error: string | null;
}
export interface ThreadModelSettings {
  /** 서버가 확인한 대화 설정이다. 실제 각 응답에서 쓴 모델의 telemetry는 아니다. */
  current: { model: string | null; effort: string | null } | null;
  currentSource: "snapshot" | "notification" | "accepted" | null;
  currentRevision: number;
  draft: { model: string | null; effort: string | null };
  draftRevision: number;
  currentPolicy: ThreadPolicy;
  policyDraft: PolicyDraft;
}
type EmptiedChoice = Pick<ThreadModelSettings, "draft" | "policyDraft">;
export interface PreparedTurnSettings {
  threadId: string;
  epoch: number;
  draftRevision: number;
  currentRevision: number;
  params: { model?: string; effort?: string; approvalPolicy?: AskForApproval; sandboxPolicy?: SandboxPolicy };
  /** 턴을 시작하기 전에 바꿀 방식이다. `turn/start` 의 안정된 인수에는 없다. */
  collaborationMode: CollaborationMode | null;
}
const EMPTY: ThreadModelSettings = {
  current: null, currentSource: null, currentRevision: 0, draft: { model: null, effort: null }, draftRevision: 0,
  currentPolicy: UNKNOWN_POLICY, policyDraft: NO_POLICY_DRAFT,
};
export const MODEL_LIST_TIMEOUT_MS = 10_000;
const MAX_PAGES = 10;
const text = (value: unknown): string | null => typeof value === "string" && value.trim() ? value : null;
const object = (value: unknown): Record<string, unknown> | null => value !== null && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : null;

function approvalPolicy(value: unknown): AskForApproval | null {
  if (rank(APPROVAL_CHOICES, value) >= 0) return value as AskForApproval;
  return object(object(value)?.granular) ? value as AskForApproval : null;
}
function sandboxPolicy(value: unknown): SandboxPolicy | null {
  const policy = object(value);
  return policy && ["readOnly", "workspaceWrite", "dangerFullAccess", "externalSandbox"].includes(policy.type as string) ? policy as SandboxPolicy : null;
}
const modeKind = (value: unknown): ModeKind | null => MODE_CHOICES.find((mode) => mode === object(value)?.mode) ?? null;

/** 현재 값을 모르거나 순서를 정할 수 없으면 넓은 권한으로 본다. */
function widerThanCurrent(draft: PolicyDraft, current: ThreadPolicy): boolean {
  const approval = rank(APPROVAL_CHOICES, current.approvalPolicy);
  if (draft.approvalPolicy !== null && (approval < 0 || rank(APPROVAL_CHOICES, draft.approvalPolicy) > approval)) return true;
  if (draft.sandbox === null) return false;
  const sandbox = rank(SANDBOX_CHOICES, current.sandbox?.type);
  if (sandbox < 0 || rank(SANDBOX_CHOICES, draft.sandbox) > sandbox) return true;
  // 보내는 workspaceWrite 는 임시 폴더 쓰기를 허용한다. 현재 값이 막고 있으면 더 넓다.
  return draft.sandbox === "workspaceWrite" && current.sandbox?.type === "workspaceWrite"
    && (current.sandbox.excludeTmpdirEnvVar || current.sandbox.excludeSlashTmp);
}

function modelPage(value: unknown): { models: ModelChoice[]; cursor: string | null } {
  const page = object(value);
  if (!page || !Array.isArray(page.data) || page.data.length > 1000 || !(page.nextCursor === null || text(page.nextCursor))) {
    throw new Error(t("session.modelsFormat"));
  }
  const models: ModelChoice[] = [];
  for (const entry of page.data) {
    const model = object(entry);
    const id = text(model?.model);
    if (!model || !id || !Array.isArray(model.supportedReasoningEfforts)) throw new Error(t("session.effortsUnknown"));
    if (model.hidden === true) continue;
    const efforts = model.supportedReasoningEfforts.map((entry: unknown) => {
      const effort = object(entry);
      const value = text(effort?.reasoningEffort);
      if (!value) throw new Error(t("session.effortsUnknown"));
      return { value, description: text(effort?.description) ?? value };
    });
    const defaultEffort = text(model.defaultReasoningEffort);
    if (efforts.length && !efforts.some((effort) => effort.value === defaultEffort)) {
      throw new Error(t("session.effortDefault"));
    }
    models.push({ isDefault: model.isDefault === true, model: id, name: hostText(text(model.displayName) ?? id, model.hostText), efforts, defaultEffort: efforts.length ? defaultEffort : null });
  }
  return { models, cursor: page.nextCursor as string | null };
}

/** 한 DesktopSession(한 호스트)의 목록과 대화별 미전송 설정만 메모리에 보관한다. */
export class NextTurnSettingsController {
  private catalog: ModelCatalog = { phase: "offline", models: [], error: null };
  private readonly threads = new Map<string, ThreadModelSettings>();
  private readonly listeners = new Set<() => void>();
  private epoch = 0;
  private loadGeneration = 0;
  private connected = false;
  private defaultsLoad = 0;
  private defaultsCwd: string | null = null;

  constructor(private readonly list: (params: ModelListParams) => Promise<unknown>,
    private readonly readConfig: (cwd: string | null) => Promise<unknown> = () => Promise.resolve(null)) {}

  catalogSnapshot = (): ModelCatalog => this.catalog;
  snapshot = (threadId: string): ThreadModelSettings => this.threads.get(threadId) ?? EMPTY;
  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  connectionChanged(connected: boolean, expectedEpoch?: number): number {
    if (expectedEpoch !== undefined && expectedEpoch !== this.epoch) return this.epoch;
    this.connected = connected;
    this.epoch++;
    this.loadGeneration++;
    this.catalog = { phase: connected ? "idle" : "offline", models: [], error: null };
    for (const [id, state] of this.threads) {
      this.threads.set(id, { ...state, current: null, currentPolicy: UNKNOWN_POLICY, currentSource: null, currentRevision: state.currentRevision + 1 });
    }
    this.publish();
    return this.epoch;
  }

  async refresh(): Promise<void> {
    if (!this.connected) return;
    const generation = ++this.loadGeneration;
    this.catalog = { ...this.catalog, phase: "loading", error: null };
    this.publish();
    const models = new Map<string, ModelChoice>();
    const cursors = new Set<string>();
    let cursor: string | null = null;
    try {
      for (let page = 0; page < MAX_PAGES; page++) {
        let timer: ReturnType<typeof setTimeout> | undefined;
        const response = await Promise.race([
          this.list({ limit: 100, includeHidden: false, ...(cursor ? { cursor } : {}) }),
          new Promise<never>((_, reject) => { timer = setTimeout(() => reject(new Error(t("session.modelsTimeout"))), MODEL_LIST_TIMEOUT_MS); }),
        ]).finally(() => { if (timer !== undefined) clearTimeout(timer); });
        if (generation !== this.loadGeneration || !this.connected) return;
        const next = modelPage(response);
        for (const model of next.models) models.set(model.model, model);
        cursor = next.cursor;
        if (!cursor) {
          this.catalog = { phase: "ready", models: [...models.values()], error: null };
          this.fillDefaults();
          this.publish();
          return;
        }
        if (cursors.has(cursor)) throw new Error(t("session.modelsRepeat"));
        cursors.add(cursor);
      }
      throw new Error(t("session.modelsTooLong"));
    } catch (error) {
      if (generation !== this.loadGeneration || !this.connected) return;
      this.catalog = { phase: "failed", models: [], error: error instanceof Error ? error.message : t("session.modelsFailed") };
      this.publish();
    }
  }

  /** `policy` 가 없으면(정책을 싣지 않는 응답) 이미 확인한 정책을 그대로 둔다. */
  observeSnapshot(threadId: string, model: unknown, effort: unknown, expectedRevision?: number,
    policy?: ObservedPolicy): void {
    this.observeCurrent(threadId, model, effort, "snapshot", expectedRevision, policy);
  }

  /** 새 스레드가 쓸 Codex 의 기본값을 읽는다. 읽지 못하면 기본값을 모르는 것으로 둔다. */
  async loadDefaults(cwd: string | null): Promise<void> {
    const load = ++this.defaultsLoad;
    const epoch = this.epoch;
    if (cwd !== this.defaultsCwd) {
      // 다른 폴더의 기본값과, 그 폴더에서 한 넓은 권한 확인은 이 폴더에 쓰지 않는다.
      const state = this.snapshot(NEW_THREAD);
      this.defaultsCwd = cwd;
      this.set(NEW_THREAD, { ...state, current: null, currentPolicy: UNKNOWN_POLICY, policyDraft: state.policyDraft.widerConfirmed ? { ...state.policyDraft, widerConfirmed: false } : state.policyDraft, draftRevision: state.draftRevision + 1 });
    }
    const response = await this.readConfig(cwd).catch(() => null);
    if (load === this.defaultsLoad && epoch === this.epoch) this.observeDefaults(response);
  }

  private observeDefaults(response: unknown): void {
    const config = object(object(response)?.config);
    const write = object(config?.sandbox_workspace_write);
    const sandbox = config?.sandbox_mode === "read-only" ? SANDBOX_PARAMS.readOnly
      : config?.sandbox_mode === "danger-full-access" ? SANDBOX_PARAMS.dangerFullAccess
        : config?.sandbox_mode === "workspace-write" ? { type: "workspaceWrite", writableRoots: write?.writable_roots ?? [], networkAccess: write?.network_access === true,
          excludeTmpdirEnvVar: write?.exclude_tmpdir_env_var === true, excludeSlashTmp: write?.exclude_slash_tmp === true } : null;
    this.observeSnapshot(NEW_THREAD, config?.model, config?.model_reasoning_effort, undefined, { approvalPolicy: config?.approval_policy, sandbox });
    if (!config) this.set(NEW_THREAD, { ...this.snapshot(NEW_THREAD), current: null });
    this.fillDefaults();
  }

  /** 설정에 모델이나 추론 수준이 없으면 Codex 는 목록의 기본 모델과 그 모델의 기본 추론 수준을 쓴다. */
  private fillDefaults(): void {
    const state = this.snapshot(NEW_THREAD);
    const { current } = state;
    const choice = current && this.catalog.models.find((entry) => current.model === null ? entry.isDefault : entry.model === current.model);
    if (choice) this.set(NEW_THREAD, { ...state, current: { model: choice.model, effort: current.effort ?? choice.defaultEffort } });
  }

  /**
   * 새 스레드 화면에서 고른 값을 방금 만든 스레드의 첫 턴에 쓴다. 쓴 값은 그 화면에서 지우고, 만드는 동안 새로 고른 값만 남긴다.
   * 비운 자리를 돌려준다: `giveBack` 이 사용자가 그 뒤에 고른 기본값과 구별한다.
   */
  adopt(threadId: string, chosen: ThreadModelSettings): EmptiedChoice {
    const state = this.snapshot(threadId);
    this.set(threadId, { ...state, draft: chosen.draft, policyDraft: chosen.policyDraft, draftRevision: state.draftRevision + 1 });
    const home = this.snapshot(NEW_THREAD);
    const emptied = { draft: { model: null, effort: null }, policyDraft: { ...NO_POLICY_DRAFT } };
    this.set(NEW_THREAD, { ...home, draft: home.draft === chosen.draft ? emptied.draft : home.draft,
      policyDraft: home.policyDraft === chosen.policyDraft ? emptied.policyDraft : home.policyDraft, draftRevision: home.draftRevision + 1 });
    return emptied;
  }

  /** 첫 메시지가 거절되어 새 스레드 화면에 남으면 그 선택도 되돌린다. 그사이 고른 값은 기본값이어도 덮지 않고, 넓은 권한은 다시 묻는다. */
  giveBack(chosen: ThreadModelSettings, emptied: EmptiedChoice): void {
    const home = this.snapshot(NEW_THREAD);
    this.set(NEW_THREAD, { ...home, draft: home.draft === emptied.draft ? chosen.draft : home.draft,
      policyDraft: home.policyDraft === emptied.policyDraft ? { ...chosen.policyDraft, widerConfirmed: false } : home.policyDraft,
      draftRevision: home.draftRevision + 1 });
  }

  observeNotification(threadId: string, model: unknown, effort: unknown, policy?: ObservedPolicy): void {
    this.observeCurrent(threadId, model, effort, "notification", undefined, policy);
  }

  private observeCurrent(threadId: string, model: unknown, effort: unknown,
    currentSource: "snapshot" | "notification", expectedRevision?: number, policy?: ObservedPolicy): void {
    if (!this.connected) return;
    const state = this.snapshot(threadId);
    if (expectedRevision !== undefined && state.currentRevision !== expectedRevision) return;
    const currentPolicy = policy ? { approvalPolicy: approvalPolicy(policy.approvalPolicy), sandbox: sandboxPolicy(policy.sandbox), mode: modeKind(policy.collaborationMode) } : state.currentPolicy;
    this.set(threadId, { ...state, current: { model: text(model), effort: text(effort) }, currentPolicy, currentSource, currentRevision: state.currentRevision + 1 });
  }

  setPolicy(threadId: string, field: "approvalPolicy" | "sandbox" | "mode", value: string | null): void {
    const choices: readonly string[] = field === "approvalPolicy" ? APPROVAL_CHOICES : field === "sandbox" ? SANDBOX_CHOICES : MODE_CHOICES;
    if (value !== null && !choices.includes(value)) throw new Error(t("session.choosePolicy"));
    const state = this.snapshot(threadId);
    this.set(threadId, { ...state, policyDraft: { ...state.policyDraft, [field]: value, widerConfirmed: false }, draftRevision: state.draftRevision + 1 });
  }

  /** 대기 중인 정책이 현재 확인한 정책보다 넓고 아직 사용자가 확인하지 않았는지이다. */
  needsPolicyConsent(threadId: string): boolean {
    const state = this.snapshot(threadId);
    return !state.policyDraft.widerConfirmed && widerThanCurrent(state.policyDraft, state.currentPolicy);
  }

  confirmWiderPolicy(threadId: string): void {
    const state = this.snapshot(threadId);
    this.set(threadId, { ...state, policyDraft: { ...state.policyDraft, widerConfirmed: true }, draftRevision: state.draftRevision + 1 });
  }

  setModel(threadId: string, model: string | null): void {
    const state = this.snapshot(threadId);
    // 모델만 상속으로 되돌린다. 따로 고른 승인·sandbox 정책은 남긴다.
    if (model === null) { this.set(threadId, { ...state, draft: { model: null, effort: null }, draftRevision: state.draftRevision + 1 }); return; }
    const choice = this.catalog.phase === "ready" && this.catalog.models.find((entry) => entry.model === model);
    if (!choice) throw new Error(t("session.chooseModel"));
    // 터미널의 수준은 사람이 고른 것이 아니고, 목록을 읽은 뒤 바뀔 수 있다. 그래서 초안에 담지 않는다.
    const effort = model === TERMINAL_SETTINGS ? null : choice.defaultEffort;
    this.set(threadId, { ...state, draft: { model, effort }, draftRevision: state.draftRevision + 1 });
  }

  setEffort(threadId: string, effort: string | null): void {
    const state = this.snapshot(threadId);
    const model = state.draft.model ?? state.current?.model;
    const choice = this.catalog.phase === "ready" && this.catalog.models.find((entry) => entry.model === model);
    if (effort !== null && (!choice || !choice.efforts.some((entry) => entry.value === effort))) {
      throw new Error(t("session.chooseEffort"));
    }
    if (effort === null && state.draft.model !== null && choice && choice.efforts.length) {
      throw new Error(t("session.chooseNewEffort"));
    }
    this.set(threadId, { ...state, draft: { ...state.draft, effort }, draftRevision: state.draftRevision + 1 });
  }

  /** 추론 수준을 한 단계 낮추거나 높인다. 끝에서는 그대로 둔다. 지금 값으로 돌아오면 바꾸지 않은 것이다. */
  stepEffort(threadId: string, step: 1 | -1): void {
    const { draft, current } = this.snapshot(threadId);
    const choice = this.catalog.phase === "ready" ? this.catalog.models.find((entry) => entry.model === (draft.model ?? current?.model)) : undefined;
    if (!choice) return;
    const kept = draft.model === null ? current?.effort ?? null : null;
    const now = draft.effort ?? kept ?? choice.defaultEffort;
    const at = choice.efforts.findIndex((entry) => entry.value === now);
    // 지금 수준을 이 모델이 더는 지원하지 않으면 모델의 기본 수준에서 시작한다.
    const next = at < 0 ? choice.efforts.find((entry) => entry.value === choice.defaultEffort) : choice.efforts[at + step];
    if (next) this.setEffort(threadId, next.value === kept ? null : next.value);
  }

  reset(threadId: string): void {
    const state = this.snapshot(threadId);
    this.set(threadId, { ...state, draft: { model: null, effort: null }, policyDraft: NO_POLICY_DRAFT, draftRevision: state.draftRevision + 1 });
  }

  validationReason(threadId: string): string | null {
    const state = this.snapshot(threadId);
    const first = threadId === NEW_THREAD;
    if (this.needsPolicyConsent(threadId)) return first
      ? t("session.firstPolicy")
      : t("session.nextPolicy");
    if (state.draft.model === null && state.draft.effort === null) return null;
    if (!this.connected || this.catalog.phase !== "ready") return first
      ? t("session.firstModels")
      : t("session.nextModels");
    const model = state.draft.model ?? state.current?.model;
    const choice = this.catalog.models.find((entry) => entry.model === model);
    if (!choice) return first
      ? t("session.firstModelGone")
      : t("session.nextModelGone");
    if (state.draft.effort !== null && !choice.efforts.some((entry) => entry.value === state.draft.effort)) return first
      ? t("session.firstEffortGone")
      : t("session.nextEffortGone");
    if (state.draft.model !== null && state.draft.model !== TERMINAL_SETTINGS && choice.efforts.length && state.draft.effort === null) return t("session.chooseNewEffort");
    return null;
  }

  prepare(threadId: string): PreparedTurnSettings {
    const reason = this.validationReason(threadId);
    if (reason) throw new Error(reason);
    const state = this.snapshot(threadId);
    const { mode } = state.policyDraft;
    const model = state.draft.model ?? state.current?.model ?? null;
    const changesMode = mode !== null && mode !== state.currentPolicy.mode;
    if (changesMode && model === null) throw new Error(t("session.modeNeedsModel"));
    return { threadId, epoch: this.epoch, draftRevision: state.draftRevision, currentRevision: state.currentRevision,
      // 지침을 비우면 Codex 가 그 방식의 지침을 쓴다.
      collaborationMode: changesMode ? { mode, settings: { model: model!, reasoning_effort: state.draft.effort ?? (state.draft.model === null ? state.current?.effort ?? null : null), developer_instructions: null } } : null,
      params: { ...(state.draft.model !== null ? { model: state.draft.model } : {}), ...(state.draft.effort !== null ? { effort: state.draft.effort } : {}),
        ...(state.policyDraft.approvalPolicy !== null ? { approvalPolicy: state.policyDraft.approvalPolicy } : {}),
        ...(state.policyDraft.sandbox !== null ? { sandboxPolicy: SANDBOX_PARAMS[state.policyDraft.sandbox] } : {}) } };
  }

  /** 서버가 방식을 바꿨다. 이어서 턴을 시작하지 못해도 바뀐 채로 남는다. 바꾸기 전에 시작한 조회의 늦은 응답은 버린다. */
  modeApplied(prepared: PreparedTurnSettings): PreparedTurnSettings {
    if (prepared.epoch !== this.epoch || !prepared.collaborationMode) return prepared;
    const state = this.snapshot(prepared.threadId);
    // 기다리는 동안 전의 방식을 다시 골랐으면 초안이 비어 있다. 이제 지금 값이 아니므로 다음 턴의 선택으로 적는다.
    const mode = state.draftRevision === prepared.draftRevision ? null : state.policyDraft.mode ?? state.currentPolicy.mode;
    this.set(prepared.threadId, { ...state, currentPolicy: { ...state.currentPolicy, mode: prepared.collaborationMode.mode },
      currentRevision: state.currentRevision + 1, policyDraft: { ...state.policyDraft, mode } });
    return { ...prepared, currentRevision: prepared.currentRevision + 1 };
  }

  /** 서버가 방식을 바꿨는지 모른다. 지금 방식을 미확인으로 두면 다음 전송이 고른 방식을 다시 보낸다. */
  modeUnanswered(prepared: PreparedTurnSettings): void {
    if (prepared.epoch !== this.epoch) return;
    const state = this.snapshot(prepared.threadId);
    this.set(prepared.threadId, { ...state, currentPolicy: { ...state.currentPolicy, mode: null }, currentRevision: state.currentRevision + 1 });
  }

  accepted(prepared: PreparedTurnSettings): void {
    if (prepared.epoch !== this.epoch || !Object.keys(prepared.params).length) return;
    const state = this.snapshot(prepared.threadId);
    const apply = state.currentSource !== "notification" || state.currentRevision <= prepared.currentRevision;
    // 성공한 전송의 설정은 이후 턴에 상속된다(`TurnStartParams`: "this turn and subsequent turns"). 창의 접속은 설정 알림을 받지 못한다:
    // Codex 는 그 알림을 실험 API 에만 보낸다. 그래서 받아들여진 값을 지금 값으로 쓴다. 겹친 조회 응답은 적용 전 설정일 수 있으므로,
    // 전송 이후의 실제 설정 알림만 보존하고 다른 조회 토큰도 revision 증가로 폐기한다.
    const { model, effort, approvalPolicy, sandboxPolicy } = prepared.params;
    // 모델을 바꾸면 지금의 추론 수준은 이어지지 않는다.
    const kept = model === undefined ? state.current?.effort ?? null : null;
    const current = model === undefined && effort === undefined ? state.current : { model: model ?? state.current?.model ?? null, effort: effort ?? kept };
    this.set(prepared.threadId, { ...state,
      current: apply ? current : state.current,
      // `turn/start` 는 일하는 방식을 바꾸지 않는다.
      currentPolicy: apply ? { approvalPolicy: approvalPolicy ?? state.currentPolicy.approvalPolicy, sandbox: sandboxPolicy ?? state.currentPolicy.sandbox, mode: state.currentPolicy.mode } : state.currentPolicy,
      // 권한 창이 권한의 출처로 보인다. 권한을 보내지 않았으면 전의 출처가 맞다.
      currentSource: apply && (approvalPolicy !== undefined || sandboxPolicy !== undefined) ? "accepted" : state.currentSource,
      currentRevision: state.currentRevision + (apply ? 1 : 0),
      draft: state.draftRevision === prepared.draftRevision ? { model: null, effort: null } : state.draft,
      policyDraft: state.draftRevision === prepared.draftRevision ? NO_POLICY_DRAFT : state.policyDraft,
    });
  }

  dispose(): void {
    this.connectionChanged(false);
    this.threads.clear();
    this.listeners.clear();
  }
  private set(threadId: string, state: ThreadModelSettings): void { this.threads.set(threadId, state); this.publish(); }
  private publish(): void { for (const listener of this.listeners) listener(); }
}
