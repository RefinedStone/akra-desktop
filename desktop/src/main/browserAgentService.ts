import { randomUUID } from "node:crypto";
import { askResultText, viewResultText } from "../shared/agentAnswer";
import type { BrowserAgentState, BrowserAutomationTool, BrowserRegistration, BrowserToolResult, ToolBundle, UiRegistrationClaim } from "../shared/browserAgent";
import { isBrowserToolName, isToolBundle } from "../shared/browserAgent";
import { isUiToolName, type AgentUiThreadState, type UiCallAnswer, type UiCallRequest } from "../shared/agentUi";
import { t } from "../shared/i18n";
import type { BrowserAgentTransport, BrowserBrokerCall } from "./browserAgentTransport";
import type { BrowserViewChange } from "./browserPanel";

interface BrowserAutomationPort {
  readonly attached: boolean;
  execute(tool: BrowserAutomationTool, args: unknown, signal: AbortSignal): Promise<BrowserToolResult>;
  dispose(): void;
}

export interface BrowserAgentHost {
  readonly command: string;
  readonly args: readonly string[];
  view(owner: number): { readonly generation: number; readonly visible: boolean; readonly profileId: string; readonly url: string; readonly title: string } | null;
  automation(owner: number, onPause: (reason: string) => void): BrowserAutomationPort;
  onViewChange(listener: (owner: number, change: BrowserViewChange) => void): () => void;
  notify(owner: number, state: BrowserAgentState): void;
  /** 이 창들 가운데 마지막으로 포커스한 창이다. 비어 있으면 null 이다. */
  lastFocused(owners: readonly number[]): number | null;
  /** Main owns the global setting. The revision fences replies across off/on transitions. */
  uiPolicy(): { readonly enabled: boolean; readonly revision: number };
  /** 창에 UI 도구 호출을 보내고 답을 받는다 (plan 36 §5.1). */
  ui(owner: number, request: Omit<UiCallRequest, "callId">): Promise<UiCallAnswer>;
  /** 대화의 UI 도구 상태가 바뀌었다. 모든 창에 알린다. */
  uiChanged(state: AgentUiThreadState): void;
  /** 보이는 창이 없는 대화에서 모델이 물었다. 모든 창의 사이드바가 알린다 (plan 36 §5.7). */
  uiAsked(thread: string): void;
}

type Broker = Pick<BrowserAgentTransport, "start" | "prepare" | "bind" | "revoke" | "answer" | "fail" | "close">;
interface BrokerCallbacks {
  onCall(call: BrowserBrokerCall): void;
  onCancel(requestId: string): void;
  onClosed(error: Error): void;
}

interface Registration {
  readonly id: string;
  readonly owner: number;
  /** 새 대화를 만든 창의 보유권. UI claim은 이 창의 browser 권한을 넘기지 않는다. */
  ownerAttached: boolean;
  lastActive?: boolean;
  readonly descriptor: BrowserRegistration;
  readonly claims: Set<string>;
  readonly bundles: readonly ToolBundle[];
  /** 사용자가 이 대화에서 AI 화면 조작을 껐다. 어느 창에서 껐든 main 이 거절한다. */
  uiDisabled: boolean;
  uiEpoch: number;
  thread: string | null;
  generation: number;
  phase: BrowserAgentState["phase"];
  reason: string | null;
  lastAction: string | null;
  engine: BrowserAutomationPort | null;
  pending: { readonly requestId: string; readonly controller: AbortController; resume?: () => void } | null;
}

interface UiClaim {
  readonly owner: number;
  readonly registration: Registration;
  readonly generation: number;
  readonly uiEpoch: number;
  committed: boolean;
}

/** 한 턴에 `ui_wait` 로 기다릴 수 있는 시간의 합이다 (plan 36 §5.6). 모델 사용량을 지킨다. */
const UI_WAIT_BUDGET_MS = 300_000;

interface UiWaitBudget {
  readonly turn: string | null;
  usedMs: number;
  pending: boolean;
}
/** `ui_wait` 한 번의 기본 기다리기이자 최대값이다. */
const UI_WAIT_MAX_MS = 10_000;

const idleState = (): BrowserAgentState => ({ phase: "idle", threadId: null, lastAction: null, reason: null, attached: false });
const textResult = (text: string): BrowserToolResult => ({ content: [{ type: "text", text }] });

export class BrowserAgentService {
  private readonly registrations = new Map<string, Registration>();
  private readonly selected = new Map<number, string | null>();
  private readonly selectionEpoch = new Map<number, symbol>();
  private readonly preparing = new Set<number>();
  private readonly threadOperations = new Map<string, Promise<void>>();
  private readonly uiClaims = new Map<string, UiClaim>();
  /** 등록이 회수되어도 대화별 OFF는 main의 수명 동안 남는다. */
  private readonly uiOptOutThreads = new Set<string>();
  private uiClaimGeneration = 0;
  private brokerStopped = false;
  private readonly ownerGeneration = new Map<number, number>();
  /** 대화마다 지금 턴과 그 턴에 `ui_wait` 로 기다린 시간이다. 창이 새 턴을 알리면 새로 센다. */
  private readonly uiWaits = new Map<string, UiWaitBudget>();
  private readonly broker: Broker;
  private readonly unsubscribe: () => void;
  private closed = false;

  constructor(private readonly host: BrowserAgentHost, createBroker: (callbacks: BrokerCallbacks) => Broker,
    private readonly uiWaitBudgetMs = UI_WAIT_BUDGET_MS) {
    this.broker = createBroker({
      onCall: (call) => { void this.call(call); },
      onCancel: (id) => {
        for (const registration of this.registrations.values()) {
          if (registration.pending?.requestId === id) registration.pending.controller.abort();
        }
      },
      onClosed: () => {
        this.brokerStopped = true;
        this.invalidateUiClaims();
        for (const registration of this.registrations.values()) {
          this.suspend(registration, "bridge_stopped");
          registration.phase = "unavailable";
          registration.uiEpoch += 1;
          this.report(registration.owner);
        }
      },
    });
    this.unsubscribe = host.onViewChange((owner, change) => {
      if (change === "shown") { this.report(owner); return; }
      for (const registration of this.registrations.values()) {
        if (registration.owner === owner) this.suspend(registration, change === "replaced" ? "profile_changed" : change);
      }
      if (change === "closed") void this.releaseOwner(owner);
    });
  }

  // A disconnected Gateway is unknown, not idle. Keep only a bit on the live
  // registration; no stale thread list survives a released owner or a renderer reload.
  reportActivity(owner: number, active: ReadonlySet<string> | null): void {
    if (!active) return;
    for (const entry of this.registrations.values()) {
      if (entry.owner === owner && entry.ownerAttached && entry.thread && entry.bundles.includes("browser")) {
        entry.lastActive = active.has(entry.thread);
      }
    }
  }

  // The focused recipient may differ from the window keeping this UI registration alive.
  lastUiOwner(owner: number, thread: string): boolean {
    const entry = this.uiRegistration(thread);
    if (!entry || entry.phase === "unavailable" || entry.uiDisabled) return false;
    const holders = new Set<number>();
    if (entry.ownerAttached) holders.add(entry.owner);
    for (const id of entry.claims) {
      const claim = this.uiClaims.get(id);
      if (claim?.committed) holders.add(claim.owner);
    }
    return holders.size === 1 && holders.has(owner);
  }

  // A bound but idle tab, a UI-only claim and an independently hosted web goal do not
  // depend on this window. Keep in-flight work visible even during a Gateway disconnect.
  exitThreads(owner: number, active: ReadonlySet<string> | undefined): string[] {
    const threads: string[] = [];
    for (const entry of this.registrations.values()) {
      if (entry.owner !== owner || !entry.ownerAttached || !entry.thread ||
          !entry.bundles.includes("browser") || entry.phase === "unavailable") continue;
      if ((active?.has(entry.thread) ?? entry.lastActive) || (entry.pending && !entry.pending.controller.signal.aborted)) {
        threads.push(entry.thread);
      }
    }
    return threads;
  }

  status(owner: number): BrowserAgentState {
    const registration = this.current(owner);
    return registration ? {
      phase: registration.phase, threadId: registration.thread, reason: registration.reason,
      lastAction: registration.lastAction, attached: registration.engine?.attached ?? false,
    } : idleState();
  }

  async prepare(owner: number, bundles: readonly ToolBundle[] = ["browser"]): Promise<BrowserRegistration> {
    if (this.preparing.has(owner)) throw new Error(t("main.browserPreparing"));
    this.preparing.add(owner);
    try { return (await this.prepareRegistration(owner, bundles, true)).descriptor; }
    finally { this.preparing.delete(owner); }
  }

  private async prepareRegistration(owner: number, bundles: readonly ToolBundle[], ownerAttached: boolean): Promise<Registration> {
    if (!bundles.length || !bundles.every((bundle, index) => isToolBundle(bundle) && bundles.indexOf(bundle) === index)) {
      throw new Error(t("main.toolSetInvalid"));
    }
    const browser = bundles.includes("browser");
    const view = this.host.view(owner);
    if (this.closed || this.brokerStopped) throw new Error(t("main.screenEnded"));
    if (browser && !view?.visible) throw new Error(t("main.openBrowserFirst"));
    const generation = this.ownerGeneration.get(owner) ?? 0;
    await this.broker.start();
    const prepared = await this.broker.prepare(bundles);
    if (this.closed || this.brokerStopped || generation !== (this.ownerGeneration.get(owner) ?? 0) ||
        (browser && (this.host.view(owner)?.generation !== view?.generation || !this.host.view(owner)?.visible))) {
      await this.broker.revoke(prepared.registrationId);
      throw new Error(t("main.browserViewChanged"));
    }
    const descriptor: BrowserRegistration = { ...prepared, bundles: [...bundles], command: this.host.command, args: this.host.args };
    const registration: Registration = {
      id: prepared.registrationId, owner, ownerAttached, descriptor, claims: new Set(), bundles: [...bundles],
      thread: null, generation: view?.generation ?? 0,
      phase: "idle", reason: null, lastAction: null, engine: null, pending: null, uiDisabled: false, uiEpoch: 0,
    };
    this.registrations.set(registration.id, registration);
    return registration;
  }

  /** 새 대화의 bind와 기존 대화의 claim을 같은 thread 단위로 직렬화한다. */
  private inThread<T>(thread: string, operation: () => Promise<T>): Promise<T> {
    const previous = this.threadOperations.get(thread) ?? Promise.resolve();
    const result = previous.then(operation);
    const finished = result.then(() => undefined, () => undefined);
    this.threadOperations.set(thread, finished);
    void finished.then(() => { if (this.threadOperations.get(thread) === finished) this.threadOperations.delete(thread); });
    return result;
  }

  async bind(owner: number, id: string, thread: string): Promise<void> {
    if (!thread.trim() || thread.length > 256) throw new Error(t("main.browserThreadInvalid"));
    await this.inThread(thread, () => this.bindRegistration(this.owned(owner, id), thread));
  }

  private async bindRegistration(registration: Registration, thread: string): Promise<void> {
    if (registration.thread !== null && registration.thread !== thread) throw new Error(t("main.browserThreadInvalid"));
    if ([...this.registrations.values()].some((entry) => entry.id !== registration.id && entry.thread === thread)) {
      throw new Error(t("main.browserThreadBusy"));
    }
    await this.broker.bind(registration.id, thread);
    if (this.registrations.get(registration.id) !== registration) throw new Error(t("main.browserCancelled"));
    registration.thread = thread;
    if (registration.bundles.includes("ui")) {
      registration.uiDisabled = this.uiOptOutThreads.has(thread);
      this.host.uiChanged(this.uiState(thread));
    }
    if (registration.bundles.includes("browser")) this.resumeRegistration(registration);
  }

  /** 같은 대화의 창들은 session file 하나를 공유하고, 각 resume은 별도의 임시 claim을 가진다. */
  async claimUi(owner: number, thread: string): Promise<UiRegistrationClaim | null> {
    if (!thread.trim() || thread.length > 256) throw new Error(t("main.screenThreadInvalid"));
    const generation = this.uiClaimGeneration;
    const ownerGeneration = this.ownerGeneration.get(owner) ?? 0;
    const current = () => !this.closed && !this.brokerStopped && generation === this.uiClaimGeneration &&
      ownerGeneration === (this.ownerGeneration.get(owner) ?? 0);
    return this.inThread(thread, async () => {
      if (!current()) throw new Error(t("main.screenCancelled"));
      if (this.uiOptOutThreads.has(thread)) return null;
      let registration = [...this.registrations.values()].find(entry => entry.thread === thread);
      // 기존 browser-only 등록의 묶음과 소유자는 바꾸지 않는다.
      if (registration && (!registration.bundles.includes("ui") || registration.uiDisabled || registration.phase === "unavailable")) return null;
      // thread/start의 ID는 creator의 bind 전에는 알 수 없다. 그 사이 다른 등록을 만들어 원본과 충돌시키지 않는다.
      if (!registration && [...this.registrations.values()].some(entry => entry.ownerAttached && entry.thread === null)) return null;
      let created = false;
      try {
        if (!registration) {
          registration = await this.prepareRegistration(owner, ["ui"], false);
          created = true;
          await this.bindRegistration(registration, thread);
        }
        if (!current()) throw new Error(t("main.screenCancelled"));
        const claimId = randomUUID();
        registration.claims.add(claimId);
        this.uiClaims.set(claimId, { owner, registration, generation, uiEpoch: registration.uiEpoch, committed: false });
        return { ...registration.descriptor, claimId };
      } catch (error) {
        if (created && registration) await this.revokeUnused(registration);
        throw error;
      }
    });
  }

  async commitUiClaim(owner: number, claimId: string): Promise<boolean> {
    const claim = this.uiClaims.get(claimId);
    if (!claim) return false;
    if (claim.owner !== owner) throw new Error(t("main.screenNotHere"));
    if (this.closed || this.brokerStopped || claim.generation !== this.uiClaimGeneration ||
        this.registrations.get(claim.registration.id) !== claim.registration || claim.registration.uiDisabled ||
        claim.uiEpoch !== claim.registration.uiEpoch) {
      await this.releaseUiClaim(owner, claimId);
      return false;
    }
    claim.committed = true;
    return true;
  }

  async releaseUiClaim(owner: number, claimId: string): Promise<void> {
    const claim = this.uiClaims.get(claimId);
    if (!claim) return;
    if (claim.owner !== owner) throw new Error(t("main.screenNotHere"));
    this.uiClaims.delete(claimId);
    claim.registration.claims.delete(claimId);
    await this.collectUnused(claim.registration);
  }

  /** 설정 전환은 준비 중인 resume만 취소한다. 이미 사용 중인 등록과 대화별 OFF는 보존한다. */
  invalidateUiClaims(): void {
    this.uiClaimGeneration += 1;
    for (const [id, claim] of this.uiClaims) {
      if (!claim.committed) void this.releaseUiClaim(claim.owner, id).catch(error => console.warn("UI claim cleanup failed", error));
    }
  }

  /** 대화의 UI 도구 등록과 켜짐이다. 모든 창이 이 값을 읽는다. */
  uiState(thread: string): AgentUiThreadState {
    const registration = this.uiRegistration(thread);
    return { threadId: thread, registered: registration !== undefined, enabled: registration !== undefined && !registration.uiDisabled,
      ...(!registration && this.uiOptOutThreads.has(thread) ? { optedOut: true } : {}) };
  }

  setUiEnabled(thread: string, enabled: boolean): AgentUiThreadState {
    const registration = this.uiRegistration(thread);
    if (!registration && !this.uiOptOutThreads.has(thread)) throw new Error(t("main.screenNotRegistered"));
    if (enabled) this.uiOptOutThreads.delete(thread);
    else this.uiOptOutThreads.add(thread);
    if (registration) {
      if (registration.uiDisabled !== !enabled) registration.uiEpoch += 1;
      registration.uiDisabled = !enabled;
    }
    const state = this.uiState(thread);
    this.host.uiChanged(state);
    return state;
  }

  /** 창이 본 대화의 턴이다. 턴이 바뀌면 `ui_wait` 예산을 새로 센다. UI 도구가 없는 대화는 기록하지 않는다. */
  uiTurn(thread: string, turn: string): void {
    if (!this.uiRegistration(thread) || this.uiWaits.get(thread)?.turn === turn) return;
    this.uiWaits.set(thread, { turn, usedMs: 0, pending: false });
  }

  private uiRegistration(thread: string): Registration | undefined {
    return [...this.registrations.values()].find((entry) => entry.thread === thread && entry.bundles.includes("ui"));
  }

  async release(owner: number, id: string): Promise<void> {
    const registration = this.owned(owner, id);
    registration.ownerAttached = false;
    this.suspend(registration, "released");
    await this.collectUnused(registration);
  }

  private collectUnused(registration: Registration): Promise<void> {
    return registration.thread === null ? this.revokeUnused(registration)
      : this.inThread(registration.thread, () => this.revokeUnused(registration));
  }

  private async revokeUnused(registration: Registration): Promise<void> {
    if (this.registrations.get(registration.id) !== registration || registration.ownerAttached || registration.claims.size) return;
    this.suspend(registration, "released");
    this.registrations.delete(registration.id);
    if (registration.thread !== null && registration.bundles.includes("ui")) {
      this.uiWaits.delete(registration.thread);
      this.host.uiChanged(this.uiState(registration.thread));
    }
    await this.broker.revoke(registration.id);
    this.report(registration.owner);
  }

  async releaseOwner(owner: number): Promise<void> {
    this.ownerGeneration.set(owner, (this.ownerGeneration.get(owner) ?? 0) + 1);
    this.selected.delete(owner);
    this.selectionEpoch.delete(owner);
    const registrations = new Set<Registration>();
    for (const [id, claim] of this.uiClaims) {
      if (claim.owner !== owner) continue;
      this.uiClaims.delete(id);
      claim.registration.claims.delete(id);
      registrations.add(claim.registration);
    }
    for (const registration of this.registrations.values()) {
      if (registration.owner !== owner || !registration.ownerAttached) continue;
      registration.ownerAttached = false;
      this.suspend(registration, "closed");
      registrations.add(registration);
    }
    for (const registration of registrations) {
      try { await this.collectUnused(registration); }
      catch (error) { console.warn("Browser registration cleanup failed", error instanceof Error ? error.message : "unknown error"); }
    }
  }

  setActiveThread(owner: number, thread: string | null): void {
    if (!this.selected.has(owner) || this.selected.get(owner) !== thread) this.selectionEpoch.set(owner, Symbol());
    this.selected.set(owner, thread);
    for (const registration of this.registrations.values()) {
      if (registration.owner === owner && registration.thread !== thread && registration.bundles.includes("browser")) this.suspend(registration, "thread_changed");
    }
    this.report(owner);
  }

  pause(owner: number, reason = "user_control"): void {
    const registration = this.current(owner);
    if (registration) this.suspend(registration, reason);
  }

  resume(owner: number): void {
    const registration = this.current(owner);
    if (!registration) throw new Error(t("main.browserThreadNone"));
    this.resumeRegistration(registration);
    registration.pending?.resume?.();
  }

  async close(): Promise<void> {
    this.closed = true;
    this.unsubscribe();
    for (const registration of this.registrations.values()) this.suspend(registration, "closed");
    this.registrations.clear();
    this.uiClaims.clear();
    this.uiOptOutThreads.clear();
    this.uiWaits.clear();
    await this.broker.close();
  }

  private current(owner: number): Registration | undefined {
    const thread = this.selected.get(owner);
    return [...this.registrations.values()].find((entry) => entry.owner === owner && entry.ownerAttached && entry.thread !== null && entry.thread === thread &&
      entry.bundles.includes("browser"));
  }

  private owned(owner: number, id: string): Registration {
    const registration = this.registrations.get(id);
    if (!registration || registration.owner !== owner || !registration.ownerAttached) throw new Error(t("main.browserNotHere"));
    return registration;
  }

  private report(owner: number): void { this.host.notify(owner, this.status(owner)); }

  private suspend(registration: Registration, reason: string): void {
    if (registration.phase !== "unavailable") {
      registration.phase = "paused";
      registration.reason = reason;
    }
    registration.pending?.controller.abort();
    registration.engine?.dispose();
    registration.engine = null;
    this.report(registration.owner);
  }

  private resumeRegistration(registration: Registration): void {
    const view = this.host.view(registration.owner);
    if (!view?.visible || !registration.thread || this.selected.get(registration.owner) !== registration.thread) throw new Error(t("main.openThreadAndBrowser"));
    if (registration.phase === "unavailable") throw new Error(t("main.browserEnded"));
    registration.engine?.dispose();
    registration.engine = this.host.automation(registration.owner, (reason) => this.suspend(registration, reason));
    registration.generation = view.generation;
    registration.phase = "active";
    registration.reason = null;
    this.report(registration.owner);
  }

  /**
   * UI 도구는 등록한 창이 아니라 그 스레드를 보이는 창이 받는다. 여럿이면 마지막으로 포커스한 창이다 (plan 36 §5.1).
   * 모든 `ui_*` 는 바로 답한다. 브라우저의 대기 호출과 섞이지 않는다.
   */
  private async uiCall(call: BrowserBrokerCall, registration: Registration): Promise<void> {
    const policy = this.host.uiPolicy();
    if (!policy.enabled || registration.uiDisabled) {
      this.broker.answer(call.requestId, {
        content: [{ type: "text", text: JSON.stringify({ status: "disabled", result: policy.enabled
          ? "The user turned off AI screen control for this conversation."
          : "AI screen control is turned off in the settings." }) }],
        isError: true,
      });
      return;
    }
    const owners = [...this.selected].filter(([, thread]) => thread === call.threadId).map(([owner]) => owner);
    const owner = this.host.lastFocused(owners);
    if (call.tool === "ui_ask" || call.tool === "ui_present") {
      // 묻기와 view 는 창을 기다리지 않는다. 카드는 대화 기록의 이 도구 호출에서 그린다. 인자는 MCP 서버가 검사했다.
      if (call.tool === "ui_ask" && owner === null) this.host.uiAsked(call.threadId);
      const result = call.tool === "ui_ask" ? askResultText(randomUUID()) : viewResultText(randomUUID());
      this.broker.answer(call.requestId, { content: [{ type: "text", text: JSON.stringify({ status: "done", result }) }] });
      return;
    }
    let args = call.arguments !== null && typeof call.arguments === "object" ? call.arguments as Record<string, unknown> : {};
    // 기다리기 예산은 main 이 센다. 창이 여럿이거나 다시 불러와도 한 턴의 합이 같다 (plan 36 §5.6).
    let budget: UiWaitBudget | undefined;
    if (call.tool === "ui_wait" && owner !== null) {
      budget = this.uiWaits.get(call.threadId) ?? { turn: null, usedMs: 0, pending: false };
      this.uiWaits.set(call.threadId, budget);
      // Concurrent calls must not spend the same remaining time or wait on the same cursor.
      if (budget.pending) {
        this.broker.answer(call.requestId, {
          content: [{ type: "text", text: JSON.stringify({ status: "denied", result: "A ui_wait call is already pending for this turn. Wait for its result or read ui_snapshot." }) }],
          isError: true,
        });
        return;
      }
      const remaining = Math.floor(this.uiWaitBudgetMs - budget.usedMs);
      if (remaining <= 0) {
        this.broker.answer(call.requestId, {
          content: [{ type: "text", text: JSON.stringify({ status: "budget_exhausted", result: "This turn has used its 5 minutes of ui_wait. Read ui_snapshot instead." }) }],
          isError: true,
        });
        return;
      }
      const requested = typeof args.timeout_ms === "number" ? args.timeout_ms : UI_WAIT_MAX_MS;
      args = { ...args, timeout_ms: Math.min(requested, remaining, UI_WAIT_MAX_MS) };
      budget.pending = true;
    }
    const uiEpoch = registration.uiEpoch;
    const selectionEpoch = owner === null ? undefined : this.selectionEpoch.get(owner);
    const started = performance.now();
    let answer: UiCallAnswer;
    try {
      answer = owner === null
        ? { status: "not_visible", text: "No Akra Desktop window shows this conversation." }
        : await this.host.ui(owner, { threadId: call.threadId, tool: call.tool as UiCallRequest["tool"], arguments: args });
    } catch {
      answer = { status: "not_visible", text: "The window could not answer." };
    } finally {
      if (budget) {
        budget.usedMs += Math.ceil(Math.max(0, performance.now() - started));
        budget.pending = false;
      }
    }
    // Any renderer reply can outlive the authority or view that started it.
    // Re-enabling or reselecting the same thread must not revive an old reply.
    const currentPolicy = this.host.uiPolicy();
    if (this.closed || this.registrations.get(registration.id) !== registration ||
        !currentPolicy.enabled || currentPolicy.revision !== policy.revision ||
        registration.uiDisabled || registration.uiEpoch !== uiEpoch) {
      answer = { status: "disabled", text: "AI screen control changed while handling the request." };
    } else if (owner !== null && (this.selected.get(owner) !== call.threadId ||
        this.selectionEpoch.get(owner) !== selectionEpoch ||
        (call.tool === "ui_wait" && this.uiWaits.get(call.threadId) !== budget))) {
      answer = { status: "not_visible", text: "The conversation or turn changed while handling the request." };
    }
    this.broker.answer(call.requestId, {
      content: [{ type: "text", text: JSON.stringify({ status: answer.status, result: answer.text }) }],
      ...(answer.status === "done" || answer.status === "needs_user" || answer.status === "awaiting_user" ? {} : { isError: true }),
    });
  }

  private async call(call: BrowserBrokerCall): Promise<void> {
    const registration = this.registrations.get(call.registrationId);
    const view = registration ? this.host.view(registration.owner) : null;
    if (registration?.thread === call.threadId && isUiToolName(call.tool) && registration.bundles.includes("ui")) {
      await this.uiCall(call, registration);
      return;
    }
    if (!registration || !registration.ownerAttached || registration.thread !== call.threadId || this.selected.get(registration.owner) !== call.threadId ||
        !isBrowserToolName(call.tool) || !registration.bundles.includes("browser")) {
      this.broker.fail(call.requestId, "not_authorized", "Browser ownership does not match this call."); return;
    }
    if (call.tool === "browser_status") {
      this.broker.answer(call.requestId, textResult(JSON.stringify({
        ...this.status(registration.owner), open: view?.visible ?? false,
        profileId: view?.profileId ?? null, url: view?.url ?? null, title: view?.title ?? null,
      }))); return;
    }
    if (registration.phase !== "active" || !view?.visible || registration.generation !== view.generation || !registration.engine) {
      this.broker.fail(call.requestId, "paused", "Open this thread's browser and resume agent control."); return;
    }
    if (registration.pending) { this.broker.fail(call.requestId, "busy", "Another browser action is running."); return; }
    const controller = new AbortController();
    const pending: NonNullable<Registration["pending"]> = { requestId: call.requestId, controller };
    registration.pending = pending;
    registration.lastAction = call.tool;
    const timeout = setTimeout(() => controller.abort(), call.tool === "browser_handoff" ? 600_000 : call.tool === "browser_wait" ? 55_000 : 30_000);
    let rejectAbort: () => void = () => undefined;
    const aborted = new Promise<never>((_, reject) => { rejectAbort = () => reject(new Error("Browser action cancelled or timed out.")); });
    controller.signal.addEventListener("abort", rejectAbort, { once: true });
    this.report(registration.owner);
    try {
      let work: Promise<BrowserToolResult>;
      if (call.tool === "browser_handoff") {
        const args = call.arguments;
        if (!args || typeof args !== "object" || !("reason" in args) || typeof args.reason !== "string" || !args.reason.trim() || args.reason.length > 240) throw new Error("A handoff reason of 1-240 characters is required.");
        registration.phase = "handoff";
        registration.reason = args.reason;
        registration.engine.dispose();
        registration.engine = null;
        work = new Promise((resolve) => { pending.resume = () => resolve(textResult("The user resumed browser control.")); });
        this.report(registration.owner);
      } else {
        work = registration.engine.execute(call.tool, call.arguments, controller.signal);
      }
      const result = await Promise.race([work, aborted]);
      if (!controller.signal.aborted && this.registrations.get(registration.id) === registration) this.broker.answer(call.requestId, result);
    } catch (error) {
      this.broker.fail(call.requestId, "action_failed", error instanceof Error ? error.message : "Browser action failed.");
    } finally {
      clearTimeout(timeout);
      controller.signal.removeEventListener("abort", rejectAbort);
      if (registration.pending === pending) registration.pending = null;
      if (registration.phase === "handoff") { registration.phase = "paused"; registration.reason = "handoff_ended"; }
      this.report(registration.owner);
    }
  }
}
