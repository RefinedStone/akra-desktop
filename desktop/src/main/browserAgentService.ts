import { randomUUID } from "node:crypto";
import { askResultText, viewResultText } from "../shared/agentAnswer";
import type { BrowserAgentState, BrowserAutomationTool, BrowserRegistration, BrowserToolResult, ToolBundle } from "../shared/browserAgent";
import { isBrowserToolName, isToolBundle } from "../shared/browserAgent";
import { isUiToolName, type AgentUiThreadState, type UiCallAnswer, type UiCallRequest } from "../shared/agentUi";
import type { BrowserAgentTransport, BrowserBrokerCall } from "./browserAgentTransport";
import type { BrowserViewChange } from "./browserPanel";

export interface BrowserAutomationPort {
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

/** 한 턴에 `ui_wait` 로 기다릴 수 있는 시간의 합이다 (plan 36 §5.6). 모델 사용량을 지킨다. */
export const UI_WAIT_BUDGET_MS = 300_000;
/** `ui_wait` 한 번의 기본 기다리기이자 최대값이다. */
const UI_WAIT_MAX_MS = 10_000;

const idleState = (): BrowserAgentState => ({ phase: "idle", threadId: null, lastAction: null, reason: null, attached: false });
const textResult = (text: string): BrowserToolResult => ({ content: [{ type: "text", text }] });

export class BrowserAgentService {
  private readonly registrations = new Map<string, Registration>();
  private readonly selected = new Map<number, string | null>();
  private readonly selectionEpoch = new Map<number, symbol>();
  private readonly preparing = new Set<number>();
  private readonly ownerGeneration = new Map<number, number>();
  /** 대화마다 지금 턴과 그 턴에 `ui_wait` 로 기다린 시간이다. 창이 새 턴을 알리면 새로 센다. */
  private readonly uiWaits = new Map<string, { turn: string | null; usedMs: number }>();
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

  status(owner: number): BrowserAgentState {
    const registration = this.current(owner);
    return registration ? {
      phase: registration.phase, threadId: registration.thread, reason: registration.reason,
      lastAction: registration.lastAction, attached: registration.engine?.attached ?? false,
    } : idleState();
  }

  async prepare(owner: number, bundles: readonly ToolBundle[] = ["browser"]): Promise<BrowserRegistration> {
    if (!bundles.length || !bundles.every((bundle, index) => isToolBundle(bundle) && bundles.indexOf(bundle) === index)) {
      throw new Error("잘못된 도구 묶음입니다.");
    }
    // UI 묶음만 있으면 브라우저 패널과 무관하다 (plan 36 §5.1).
    const browser = bundles.includes("browser");
    const view = this.host.view(owner);
    if (this.closed || (browser && !view?.visible)) throw new Error("브라우저 패널을 먼저 여세요.");
    if (this.preparing.has(owner)) throw new Error("브라우저 연결을 준비하고 있습니다.");
    const generation = this.ownerGeneration.get(owner) ?? 0;
    this.preparing.add(owner);
    try {
      await this.broker.start();
      const prepared = await this.broker.prepare(bundles);
      if (this.closed || generation !== (this.ownerGeneration.get(owner) ?? 0) ||
          (browser && (this.host.view(owner)?.generation !== view?.generation || !this.host.view(owner)?.visible))) {
        await this.broker.revoke(prepared.registrationId);
        throw new Error("브라우저 보기가 바뀌었습니다. 다시 연결하세요.");
      }
      this.registrations.set(prepared.registrationId, {
        id: prepared.registrationId, owner, bundles: [...bundles], thread: null, generation: view?.generation ?? 0,
        phase: "idle", reason: null, lastAction: null, engine: null, pending: null, uiDisabled: false, uiEpoch: 0,
      });
      return { ...prepared, bundles: [...bundles], command: this.host.command, args: this.host.args };
    } finally {
      this.preparing.delete(owner);
    }
  }

  async bind(owner: number, id: string, thread: string): Promise<void> {
    const registration = this.owned(owner, id);
    if (!thread.trim() || thread.length > 256 || registration.thread !== null && registration.thread !== thread) throw new Error("잘못된 브라우저 대화입니다.");
    if ([...this.registrations.values()].some((entry) => entry.id !== id && entry.thread === thread)) throw new Error("다른 창이 이 브라우저 대화를 사용 중입니다.");
    await this.broker.bind(id, thread);
    if (this.registrations.get(id) !== registration) throw new Error("브라우저 연결이 취소됐습니다.");
    registration.thread = thread;
    if (registration.bundles.includes("ui")) this.host.uiChanged(this.uiState(thread));
    if (registration.bundles.includes("browser")) this.resumeRegistration(registration);
  }

  /** 대화의 UI 도구 등록과 켜짐이다. 모든 창이 이 값을 읽는다. */
  uiState(thread: string): AgentUiThreadState {
    const registration = this.uiRegistration(thread);
    return { threadId: thread, registered: registration !== undefined, enabled: registration !== undefined && !registration.uiDisabled };
  }

  setUiEnabled(thread: string, enabled: boolean): AgentUiThreadState {
    const registration = this.uiRegistration(thread);
    if (!registration) throw new Error("이 대화에는 AI 화면 조작이 등록되지 않았습니다.");
    if (registration.uiDisabled !== !enabled) registration.uiEpoch += 1;
    registration.uiDisabled = !enabled;
    const state = this.uiState(thread);
    this.host.uiChanged(state);
    return state;
  }

  /** 창이 본 대화의 턴이다. 턴이 바뀌면 `ui_wait` 예산을 새로 센다. UI 도구가 없는 대화는 기록하지 않는다. */
  uiTurn(thread: string, turn: string): void {
    if (!this.uiRegistration(thread) || this.uiWaits.get(thread)?.turn === turn) return;
    this.uiWaits.set(thread, { turn, usedMs: 0 });
  }

  private uiRegistration(thread: string): Registration | undefined {
    return [...this.registrations.values()].find((entry) => entry.thread === thread && entry.bundles.includes("ui"));
  }

  async release(owner: number, id: string): Promise<void> {
    const registration = this.owned(owner, id);
    this.suspend(registration, "released");
    this.registrations.delete(id);
    if (registration.thread !== null && registration.bundles.includes("ui")) {
      this.uiWaits.delete(registration.thread);
      this.host.uiChanged(this.uiState(registration.thread));
    }
    await this.broker.revoke(id);
    this.report(owner);
  }

  async releaseOwner(owner: number): Promise<void> {
    this.ownerGeneration.set(owner, (this.ownerGeneration.get(owner) ?? 0) + 1);
    this.selected.delete(owner);
    this.selectionEpoch.delete(owner);
    for (const registration of [...this.registrations.values()]) {
      if (registration.owner !== owner) continue;
      try { await this.release(owner, registration.id); }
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
    if (!registration) throw new Error("연결된 브라우저 대화가 없습니다.");
    this.resumeRegistration(registration);
    registration.pending?.resume?.();
  }

  async close(): Promise<void> {
    this.closed = true;
    this.unsubscribe();
    for (const registration of this.registrations.values()) this.suspend(registration, "closed");
    this.registrations.clear();
    await this.broker.close();
  }

  private current(owner: number): Registration | undefined {
    const thread = this.selected.get(owner);
    return [...this.registrations.values()].find((entry) => entry.owner === owner && entry.thread !== null && entry.thread === thread &&
      entry.bundles.includes("browser"));
  }

  private owned(owner: number, id: string): Registration {
    const registration = this.registrations.get(id);
    if (!registration || registration.owner !== owner) throw new Error("이 창의 브라우저 연결이 아닙니다.");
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
    if (!view?.visible || !registration.thread || this.selected.get(registration.owner) !== registration.thread) throw new Error("해당 대화와 브라우저 패널을 열어 주세요.");
    if (registration.phase === "unavailable") throw new Error("브라우저 연결이 종료됐습니다. 새 브라우저 대화를 시작하세요.");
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
    let budget: { turn: string | null; usedMs: number } | undefined;
    if (call.tool === "ui_wait" && owner !== null) {
      budget = this.uiWaits.get(call.threadId) ?? { turn: null, usedMs: 0 };
      this.uiWaits.set(call.threadId, budget);
      const remaining = this.uiWaitBudgetMs - budget.usedMs;
      if (remaining <= 0) {
        this.broker.answer(call.requestId, {
          content: [{ type: "text", text: JSON.stringify({ status: "budget_exhausted", result: "This turn has used its 5 minutes of ui_wait. Read ui_snapshot instead." }) }],
          isError: true,
        });
        return;
      }
      const requested = typeof args.timeout_ms === "number" ? args.timeout_ms : UI_WAIT_MAX_MS;
      args = { ...args, timeout_ms: Math.min(requested, remaining) };
    }
    const uiEpoch = registration.uiEpoch;
    const selectionEpoch = owner === null ? undefined : this.selectionEpoch.get(owner);
    const started = Date.now();
    let answer: UiCallAnswer = owner === null
      ? { status: "not_visible", text: "No Akra Desktop window shows this conversation." }
      : await this.host.ui(owner, { threadId: call.threadId, tool: call.tool as UiCallRequest["tool"], arguments: args });
    if (budget) budget.usedMs += Date.now() - started;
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
    if (!registration || registration.thread !== call.threadId || this.selected.get(registration.owner) !== call.threadId ||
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
