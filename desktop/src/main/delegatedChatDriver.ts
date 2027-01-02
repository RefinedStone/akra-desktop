
import { createHash } from "node:crypto";

import {
  acquireHostLease, ChatSessionService, selectChatHome, type CdpPort, type ChatBoundStopAuthority, type ChatBoundStopPermit,
  type ChatBoundStopReceipt, type ChatBoundStopScope, type ChatObservation, type HostLease, type PagePort,
} from "akra-tunnel-core/chat";
import { resolveTunnelHome } from "akra-tunnel-core/tunnel";

import type { ChatImage } from "../delegation/chatImages";
import type { ChatApprovalChoice, ChatDispatchOptions, ChatMethod, ChatNativeApproval, ChatReport } from "../delegation/messages";
import { CHAT_CONVERSATION, MAX_CHAT_RESUMES, type DelegatedChatSession } from "../shared/delegatedChat";
import type { TunnelConnection, TunnelInstall } from "./delegatedTunnelStatus";
import { GoalPageActivity, isGoalPageReadFresh, sampleGoalPage } from "./goalPageActivity";
import { writeChatUploads } from "./chatUploads";

const DELIVERY = {
  not_sent: "not_sent",
  sending: "sending",
  host_acknowledged: "accepted",
  message_observed: "observed",
  progress_observed: "observed",
  send_uncertain: "uncertain",
} as const satisfies Record<ChatObservation["delivery"], string>;

const PHASE = {
  running: "working",
  complete: "complete",
  stopped: "stopped",
  failed: "failed",
  disconnected: "disconnected",
  blocked: "blocked",
  // The Gateway classifies a failed rate_limited attempt as quota, like a Codex usage limit.
  limited: "failed",
  unknown: "unknown",
  load_failed: "unreachable",
} as const satisfies Record<ChatObservation["phase"], string>;

function wireReason(value: ChatObservation): string | undefined {
  if (value.phase === "limited") return "rate_limited";
  if (value.reason) return value.reason.startsWith("chat_") ? value.reason : "chat_" + value.reason;
  if (value.delivery === "not_sent" && value.phase === "load_failed") return "chat_preflight_unconfirmed";
  return value.phase === "blocked" ? "chat_page_blocked" : undefined;
}

function wireObservation(value: ChatObservation, cooldownMs?: number) {
  const reason = wireReason(value);
  return {
    delivery: DELIVERY[value.delivery],
    phase: PHASE[value.phase],
    ...(reason && { reason }),
    ...(value.phase === "limited" && cooldownMs && cooldownMs > 0 && { retryAt: Date.now() + cooldownMs }),
    recovery: value.recovery,
    recoveryExhausted: value.recovery === "exhausted",
    resumes: value.resumes,
    evidence: value.evidence,
    ...(value.chatUrl && CHAT_CONVERSATION.test(value.chatUrl) ? { conversationUrl: value.chatUrl } : {}),
    // The card text goes only to the Gateway caller; the core keeps only the card id.
    ...(value.approval && { approval: value.approval }),
  };
}

// No durable observation is available yet. Sending preserves a previous accepted/uncertain
// delivery in the Gateway; not_sent/unknown is a legacy queue acknowledgement mapped to accepted.
const PENDING = { delivery: "sending", phase: "unknown" } as const;
const MISSING = { delivery: "uncertain", phase: "unreachable", reason: "chat_job_missing" } as const;
const ACCOUNT_UNKNOWN = { delivery: "not_sent", phase: "blocked", reason: "chat_account_unknown", recovery: "none", resumes: 0 } as const;
const ACCOUNT_MISMATCH = { ...ACCOUNT_UNKNOWN, reason: "chat_account_mismatch" } as const;
const NOT_SENT = { ...ACCOUNT_UNKNOWN, reason: "chat_preflight_unconfirmed" } as const;
/** The core asks again before every input of a bound send. One proven match covers the inputs of this time. */
const SEND_PROOF_MS = 2_000;
/** A turn that kept the page after its stop frees it when it shows no running for this time. */
const QUIET_MS = 10_000;
/** After these the one stop of the turn is used. Every other receipt changed nothing. */
const STOP_CONSUMED = new Set<ChatBoundStopReceipt["state"]>(["stopped", "approval_cancelled", "unconfirmed", "replayed"]);

type AccountMatch = "unknown" | "match" | "mismatch";
type ChatReadiness = "unknown" | "ready" | "login_required" | "challenge" | "unreachable";
export interface ChatPageStatus {
  readiness: ChatReadiness;
  accountMatch: AccountMatch;
}
type Submission = {
  instruction: string;
  session: DelegatedChatSession;
  maxResumes: number;
  expectedAccountId?: string;
  requireAccountMatch?: boolean;
  previousGoalTurn?: string;
  previousMarker?: string;
  model?: string;
  effort?: number;
  connector?: { name: string; appId: string };
  attachments?: ChatImage[];
  boundStopScope?: ChatBoundStopScope;
  /** When the page account last matched, for a bound send. */
  matchedAt?: number;
  /** Why the last account check of a bound send failed. */
  refusal?: typeof ACCOUNT_UNKNOWN | typeof ACCOUNT_MISMATCH;
};

export function delegatedChatHome(): string {
  return resolveTunnelHome();
}

function guardedCdp(cdp: CdpPort, assertActive: () => void, checkAccount?: () => Promise<void>): CdpPort {
  return {
    attach(version) { assertActive(); return cdp.attach(version); },
    isAttached: () => cdp.isAttached(),
    async sendCommand(method, params) {
      assertActive();
      if (method === "DOM.setFileInputFiles" && checkAccount) {
        await checkAccount();
        assertActive();
      }
      const result = await cdp.sendCommand(method, params);
      assertActive();
      return result;
    },
    on(event, listener) { assertActive(); return cdp.on(event, listener); },
    off: (event, listener) => cdp.off?.(event, listener),
  };
}

/** Owns the one foreground job for the one page. Core owns the durable job IDs and send semantics. */
export class DelegatedChatDriver {
  private lease: HostLease | null = null;
  private service: ChatSessionService | undefined;
  private unavailable: "chat_host_busy" | "chat_launcher_busy" | "chat_home_migration_broken" | "chat_home_migration_unavailable" = "chat_host_busy";
  private serial = Promise.resolve();
  private readonly activity = new Map<string, GoalPageActivity>();
  private readonly queued = new Map<string, Submission>();
  /** Refusals the core does not persist: account checks and the rate-limit cooldown. */
  private readonly denied = new Map<string, object>();
  /** The approval card each request last showed. A choice for any other card is stale. */
  private readonly approvals = new Map<string, string>();
  /** Request and card pairs that already received a choice, from any window, and stopped requests. */
  private readonly decided = new Set<string>();
  /** The choice being clicked. A stop request marks it so the page refuses the remaining input. */
  private approving: { id: string; cardId: string; abort: AbortController; expiresAtMs?: number } | undefined;
  /** The account that `stopBound` named for a turn. The scope fixes it, so requests for one turn agree. */
  private readonly stopping = new Map<string, string>();
  /** A turn that kept the page because its stop did not confirm an end. The Gateway no longer observes it. */
  private unstopped: { id: string; quietSince?: number } | undefined;
  private active: { id: string; observation: ChatObservation | null } | undefined;
  private starting: Promise<void> | undefined;
  private submitting: { id: string; submission: Submission } | undefined;
  private closing = false;
  private closingTask: Promise<void> | undefined;

  constructor(private readonly options: {
    home: string;
    migration?: Omit<Parameters<typeof selectChatHome>[0], "sourceHome">;
    /** With `stopAccountId` the page can also run a bound stop for that account. */
    pageFor(id: string, stopAccountId?: string): PagePort | Promise<PagePort>;
    /** Binds sends to one turn, so a stop reaches that turn only (#3787). Absent: this host accepts no scope. */
    boundStop?: {
      hostId: string;
      /** A stop never opens a page. */
      hasPage(): boolean;
      /** Ends when a person takes the page, the computer sleeps, or this driver closes. */
      signal(): AbortSignal;
    };
    manual(): boolean;
    closePage(): void;
    pageStatus?(expectedAccountId?: string): Promise<ChatPageStatus>;
    confirmApproval?(request: ChatNativeApproval, choice: ChatApprovalChoice, signal: AbortSignal): Promise<boolean>;
    tunnelStatus?(): Promise<{ install: TunnelInstall; connection: TunnelConnection }>;
    /** The core's real wait before a second look at a finished answer. Tests shorten it; production keeps the core default. */
    settleMs?: number;
    /** Tests shorten `QUIET_MS`. */
    quietMs?: number;
  }) {}

  dispatch(
    method: ChatMethod, id: string, instruction?: string, options?: ChatDispatchOptions,
    report?: (value: ChatReport) => void,
  ): Promise<unknown> {
    if (method === "status") return this.status(options?.expectedAccountId);
    // Not in the serial queue: an open approval prompt holds it, and this stop has to end that prompt.
    if (method === "stopBound") return this.stopBound(id, options);
    if (method === "stop") {
      // Before the serial queue: a stop ends every choice for the request, also one waiting to click.
      this.decide(JSON.stringify([id]));
      if (this.approving?.id === id) this.approving.abort.abort();
    }
    return this.run(async () => {
      this.assertOpen();
      const service = await this.core();
      this.assertOpen();
      // Without the lease we cannot read this ID's durable delivery. Never guess not_sent.
      if (!service) throw new Error(this.unavailable === "chat_launcher_busy" ? "chat_host_busy" : this.unavailable);
      if (method === "submit") {
        const denied = this.denied.get(id);
        if (denied) return denied;
        if (this.queued.has(id)) return this.options.manual() ? this.view(null) : PENDING;
        if (this.active?.id === id) {
          return this.active.observation ? this.view(this.active.observation) : PENDING;
        }
        const submission: Submission = {
          instruction: instruction!,
          session: options?.session ?? { mode: "new" },
          maxResumes: options?.maxResumes ?? MAX_CHAT_RESUMES,
          expectedAccountId: options?.expectedAccountId,
          requireAccountMatch: options?.requireAccountMatch,
          previousGoalTurn: options?.previousGoalTurn,
          model: options?.model,
          effort: options?.effort,
          connector: options?.connector,
          attachments: options?.attachments,
          boundStopScope: options?.boundStopScope,
        };
        if (this.active || this.queued.size || this.options.manual()) {
          if (this.queued.size >= 32) throw new Error("chat_queue_full");
          this.queued.set(id, submission);
          return this.options.manual() ? this.view(null) : PENDING;
        }
        this.start(service, id, submission);
        return PENDING;
      }
      if (method === "resolveApproval") return this.resolveApproval(service, id, options);
      if (method === "readResult") {
        const result = await service.readResultEvidence(id);
        if (result === null) throw new Error("chat_result_unavailable");
        if (result.text.trim() && Buffer.byteLength(result.text) <= 1_048_576) report?.({ type: "result", result: result.text });
        return result;
      }
      if (method === "stop") {
        if (this.queued.delete(id)) return {};
        if (this.denied.has(id)) return {};
        // Persist before any reason that prevents operating Stop, including manual mode.
        // The in-memory stop marker only protects this process, not the next host.
        await service.cancelApproval(id);
        if (this.starting) throw new Error("chat_send_in_progress");
        // The Gateway asks one time and then sends its next job. So an unconfirmed stop must also free the page.
        if (this.active?.id === id) this.active = undefined;
        if (this.options.manual()) throw new Error("chat_manual_action");
        const value = await service.stop(id);
        if (!value || (value.phase !== "stopped" && value.phase !== "complete")) throw new Error("chat_stop_unconfirmed");
        return {};
      }
      const denied = this.denied.get(id);
      if (denied) return denied;
      if (this.options.manual()) {
        if (this.starting && this.active?.id === id) {
          return { ...PENDING, phase: "blocked", reason: "chat_manual_action" };
        }
        return this.view(this.active?.id === id ? this.active.observation : null);
      }
      if (this.starting && this.active?.id === id) return PENDING;
      if (this.queued.has(id) && this.active && this.active.id !== this.unstopped?.id) return PENDING;
      if (this.starting) throw new Error("chat_send_in_progress");
      if (this.active && this.active.id === this.unstopped?.id && this.queued.has(id)) {
        // Nobody else looks at this turn. The next send starts after it ends, never in the middle of its answer.
        const kept = this.unstopped;
        const value = await service.observe(kept.id);
        if (value) this.settle(kept.id, value);
        // An open card or an answer without an end mark must not hold the page for ever.
        if (value?.phase === "running" || value?.recovery === "in_progress") kept.quietSince = undefined;
        else if (Date.now() - (kept.quietSince ??= Date.now()) >= (this.options.quietMs ?? QUIET_MS)) this.active = undefined;
      }
      if (!this.active && this.queued.has(id)) {
        const [nextId, prompt] = this.queued.entries().next().value!;
        this.queued.delete(nextId);
        this.start(service, nextId, prompt);
        return PENDING;
      }
      if (this.queued.has(id)) return PENDING;
      // The core can restore a conversation during observation. Let only the
      // foreground job navigate while another job is using the shared page.
      if (this.active && this.active.id !== id) return PENDING;
      const activity = this.activity.get(id);
      const saved = activity?.sample;
      if (activity) activity.sample = undefined;
      const value = await service.observe(id);
      if (value) {
        this.settle(id, value);
        this.noteApproval(id, value);
        if (value.phase === "running" && value.delivery === "progress_observed") {
          report?.({ type: "checkpoint", message: "Assistant progress observed in the delegated chat." });
        }
      }
      const sample = this.activity.get(id)?.sample ?? (value?.phase === "complete" ? saved : undefined);
      return value ? { ...this.view(value), ...(sample && { pageActivity: sample }) } : MISSING;
    });
  }

  /** The receipt says what happened to this turn. No receipt leads to the unbound `stop`. */
  private async stopBound(id: string, options?: ChatDispatchOptions): Promise<ChatBoundStopReceipt> {
    const { boundStopScope: scope, expectedAccountId, stopExpiresAtMs } = options ?? {};
    if (!scope || !expectedAccountId || !stopExpiresAtMs) throw new Error("chat_request_invalid");
    const service = this.service ?? await this.run(() => this.core());
    this.assertOpen();
    if (!service) throw new Error(this.unavailable);
    // The core checks this too, but it does not know a waiting send.
    if (Date.now() >= stopExpiresAtMs) return { state: "expired" };
    const waiting = this.queued.get(id);
    if (waiting) {
      if (JSON.stringify(waiting.boundStopScope) !== JSON.stringify(scope)) return { state: "denied" };
      this.queued.delete(id);
      return { state: "stopped" };
    }
    // This send was refused before the core kept a job, so nothing runs.
    if (this.denied.has(id)) return { state: "stopped" };
    this.stopping.set(id, expectedAccountId);
    const receipt = await service.stopBound({ requestId: id, scope, expiresAtMs: stopExpiresAtMs });
    if (STOP_CONSUMED.has(receipt.state)) this.decide(JSON.stringify([id]));
    if (this.active?.id === id) {
      // Only a seen end frees the page. The next send must not start while this turn can still run.
      if (receipt.state === "stopped") this.active = undefined;
      else if (this.unstopped?.id !== id) this.unstopped = { id };
    }
    return receipt;
  }

  private stopAuthority(host: NonNullable<ConstructorParameters<typeof DelegatedChatDriver>[0]["boundStop"]>): ChatBoundStopAuthority {
    return {
      verify: async (scope, stage) => {
        const id = scope.turnId;
        const sending = stage === "bind" || stage === "submit_effect";
        const submission = sending && this.submitting?.id === id ? this.submitting.submission : undefined;
        const accountId = sending ? submission?.expectedAccountId : this.stopping.get(id);
        if (this.closing || this.options.manual() || scope.webHostId !== host.hostId || !accountId
          || createHash("sha256").update(accountId).digest("hex") !== scope.accountFingerprint) return null;
        const signal = host.signal();
        if (submission?.matchedAt === undefined || Date.now() - submission.matchedAt > SEND_PROOF_MS || stage === "bind") {
          const checkedAt = Date.now();
          const { accountMatch } = await this.pageStatus(accountId);
          if (submission) {
            submission.matchedAt = accountMatch === "match" ? checkedAt : undefined;
            submission.refusal = accountMatch === "match" ? undefined
              : accountMatch === "mismatch" ? ACCOUNT_MISMATCH : ACCOUNT_UNKNOWN;
          }
          if (accountMatch !== "match") return null;
        }
        return this.closing || this.options.manual() || signal.aborted ? null : signal;
      },
      activePage: async (scope) => {
        const id = scope.turnId;
        if ((this.active && this.active.id !== id) || this.options.manual() || !host.hasPage()) return null;
        const page = await this.options.pageFor(id, this.stopping.get(id));
        return { ...page, assertActive: () => { this.assertOpen(); page.assertActive?.(); } };
      },
      submissionPage: (scope, signal) => this.pageFor(scope.turnId, signal),
      cancelPendingApproval: (scope, cardId, permit) => this.cancelApproval(scope.turnId, cardId, permit),
    };
  }

  /** Ends the open prompt of this card, if any. The core refuses every later choice for the turn. */
  private cancelApproval(id: string, cardId: string, { signal, expiresAtMs }: ChatBoundStopPermit): boolean {
    if (signal.aborted || Date.now() >= expiresAtMs) return false;
    if (this.approving?.id === id) {
      if (this.approving.cardId !== cardId) return false;
      this.approving.abort.abort();
    }
    return true;
  }

  private async status(expectedAccountId?: string) {
    if (this.closing) return { state: "unavailable", reason: "chat_driver_closed" };
    const [[service, page], runtime] = await Promise.all([
      this.run(async () => {
        const service = await this.core();
        return [service, service ? await this.pageStatus(expectedAccountId) : undefined] as const;
      }),
      this.options.tunnelStatus?.(),
    ]);
    if (this.closing) return { state: "unavailable", reason: "chat_driver_closed" };
    // After a rate limit the core refuses submits for cooldownMs. The Gateway holds the backend until retryAt.
    const cooldownMs = service?.status().cooldownMs;
    return {
      state: service && !cooldownMs ? "ready" : "unavailable",
      ...(!service && { reason: this.unavailable }),
      ...(cooldownMs && { reason: "rate_limited", retryAt: Date.now() + cooldownMs }),
      accountMatch: page?.accountMatch ?? "unknown",
      tunnel: { ...runtime, host: !!service, readiness: page?.readiness, manual: this.options.manual() },
    };
  }

  close(): Promise<void> {
    if (this.closingTask) return this.closingTask;
    // Fence every page effect synchronously, before an awaited send or lease can resume.
    this.closing = true;
    this.approving?.abort.abort();
    this.queued.clear();
    this.activity.clear();
    this.denied.clear();
    this.approvals.clear();
    let pageFailure: unknown;
    try { this.options.closePage(); } catch (error) { pageFailure = error; }
    this.closingTask = this.run(async () => {
      try {
        await this.starting;
      } finally {
        await this.lease?.release();
        this.lease = null;
        this.service = undefined;
      }
      if (pageFailure) throw pageFailure;
    });
    return this.closingTask;
  }

  private start(service: ChatSessionService, id: string, submission: Submission): void {
    this.active = { id, observation: null };
    this.starting = Promise.resolve().then(async () => {
      this.assertOpen();
      const { session, instruction, maxResumes, model, effort, connector, attachments, boundStopScope } = submission;
      if (submission.previousGoalTurn) {
        const previous = submission.previousGoalTurn;
        submission.previousMarker = this.activity.get(previous)?.marker
          ?? (await service.readResultEvidence(previous))?.marker;
        if (session.mode !== "continue" || !submission.previousMarker) {
          this.deny(id, { delivery: "not_sent", phase: "blocked", reason: "chat_previous_turn_unknown" });
          this.active = undefined;
          return;
        }
      }
      this.submitting = { id, submission };
      // The core uploads the files before it types; they are deleted once the send settles.
      const uploads = attachments?.length ? await writeChatUploads(attachments) : undefined;
      let value: ChatObservation;
      try {
        value = await service.submit({ requestId: id, session, instruction, maxResumes, model, effort, connector,
          ...(uploads && { attachments: uploads.files }), ...(boundStopScope && { boundStopScope }) });
      } catch (error) {
        // The core stores a job before it touches the page. Without a stored job, nothing was sent.
        if (boundStopScope && !await service.observe(id)) this.deny(id, submission.refusal ?? NOT_SENT);
        throw error;
      } finally {
        if (uploads) await uploads.dispose();
      }
      if (submission.refusal && value.delivery === "not_sent") this.deny(id, submission.refusal);
      // The core keeps no job for a send refused during its cooldown. Answer later observations here.
      if (value.reason === "cooldown") this.deny(id, wireObservation(value, service.status().cooldownMs));
      this.settle(id, value);
    }).catch(() => {
      this.active = undefined;
    }).finally(() => { this.starting = undefined; this.submitting = undefined; });
  }

  private deny(id: string, value: object) {
    if (this.denied.size >= 128) this.denied.delete(this.denied.keys().next().value!);
    this.denied.set(id, value);
  }

  /**
   * Clicks Allow once or Deny of the card the request showed last (plan 37 §5.3, B9). One choice per card:
   * a duplicate is refused even when the first one did not click, and an unknown result is never retried.
   */
  private async resolveApproval(service: ChatSessionService, id: string, options?: ChatDispatchOptions) {
    const choice = options?.approval;
    if (!choice) throw new Error("chat_request_invalid");
    const refuse = (reason: string) => ({ clicked: false, reason });
    const key = JSON.stringify([id, choice.cardId]);
    if (this.decided.has(JSON.stringify([id]))) return refuse("approval_cancelled");
    if (this.decided.has(key)) return refuse("approval_repeated");
    if (this.options.manual()) return refuse("chat_manual_action");
    if (this.approvals.get(id) !== choice.cardId) return refuse("approval_changed");
    const expiresAtMs = options.nativeApproval?.expiresAtMs;
    const approving = { id, cardId: choice.cardId, abort: new AbortController(), expiresAtMs };
    const expiryTimer = expiresAtMs === undefined ? undefined
      : setTimeout(() => approving.abort.abort(), Math.max(0, Math.min(70_000, expiresAtMs - Date.now())));
    this.approving = approving;
    try {
      // The core rechecks the card, its page and Stop right before each mouse event. The account is checked here.
      const { accountMatch } = await this.pageStatus(options.expectedAccountId);
      this.assertOpen();
      if (accountMatch !== "match") return refuse(accountMatch === "mismatch" ? ACCOUNT_MISMATCH.reason : ACCOUNT_UNKNOWN.reason);
      if (approving.abort.signal.aborted) return refuse("approval_cancelled");
      if (options.nativeApproval) {
        const { expiresAtMs } = options.nativeApproval;
        if (Date.now() >= expiresAtMs) return refuse("approval_expired");
        const confirmed = await this.options.confirmApproval?.(options.nativeApproval, choice, approving.abort.signal);
        if (!confirmed || approving.abort.signal.aborted || this.options.manual()) return refuse("approval_cancelled");
        const current = await this.pageStatus(options.expectedAccountId);
        if (current.accountMatch !== "match") return refuse("approval_identity_changed");
        if (Date.now() >= expiresAtMs || approving.abort.signal.aborted || this.options.manual()) return refuse("approval_expired");
      }
      this.decide(key);
      // Each page call of the core, including every mouse event, checks `approving.cancelled` first.
      return await this.approve(service, id, choice);
    } finally {
      clearTimeout(expiryTimer);
      if (this.approving === approving) this.approving = undefined;
    }
  }

  private async approve(service: ChatSessionService, id: string, choice: ChatApprovalChoice) {
    const result = await service.resolveApproval(id, choice);
    if (!result) return { clicked: false, reason: "chat_job_missing" };
    this.settle(id, result.observation);
    this.noteApproval(id, result.observation);
    return { clicked: result.clicked, ...(result.reason && { reason: result.reason }), observation: this.view(result.observation) };
  }

  private decide(key: string) {
    if (this.decided.size >= 256) this.decided.delete(this.decided.values().next().value!);
    this.decided.add(key);
  }

  private noteApproval(id: string, value: ChatObservation) {
    this.approvals.delete(id);
    if (value.approvalCancelled) this.decide(JSON.stringify([id]));
    if (!value.approval) return;
    if (this.approvals.size >= 128) this.approvals.delete(this.approvals.keys().next().value!);
    this.approvals.set(id, value.approval.id);
  }

  private settle(id: string, value: ChatObservation) {
    if (this.active?.id !== id) return;
    // A rate limit ends the foreground job like a failure, so the next job can start after the cooldown.
    const definitive = ["complete", "stopped", "failed", "limited"].includes(value.phase);
    // A stop during the send is refused, and the Gateway does not ask again. The page is free when the send ends.
    const stopRequested = this.decided.has(JSON.stringify([id])) && this.unstopped?.id !== id;
    const cannotProceed = value.recovery === "exhausted" || value.delivery === "not_sent" || stopRequested;
    this.active = definitive || cannotProceed ? undefined : { id, observation: value };
  }

  private view(value: ChatObservation | null) {
    const observation = value ? wireObservation(value, this.service?.status().cooldownMs) : MISSING;
    if (this.options.manual()) {
      return { ...(value ? observation : PENDING), phase: "blocked", reason: "chat_manual_action" };
    }
    return observation;
  }

  private async pageStatus(expectedAccountId?: string): Promise<ChatPageStatus> {
    return this.options.pageStatus?.(expectedAccountId).catch(() => ({ readiness: "unreachable", accountMatch: "unknown" }))
      ?? { readiness: "unknown", accountMatch: "unknown" };
  }

  private async core(): Promise<ChatSessionService | undefined> {
    if (this.closing) return undefined;
    if (this.service) return this.service;
    let home = this.options.home;
    let lease: HostLease | null;
    this.unavailable = "chat_host_busy";
    if (this.options.migration) {
      try {
        const selected = await selectChatHome({ sourceHome: home, ...this.options.migration });
        if (selected.state === "busy") {
          if (selected.blockedBy === "source") this.unavailable = "chat_launcher_busy";
          return undefined;
        }
        home = selected.home;
        lease = selected.lease;
        if (selected.incompleteStages.length) {
          console.warn("Delegated chat preserved incomplete migration stages", selected.incompleteStages);
        }
      } catch (error) {
        this.unavailable = error instanceof Error && error.message === "CHAT_HOME_MIGRATION_BROKEN"
          ? "chat_home_migration_broken" : "chat_home_migration_unavailable";
        return undefined;
      }
    } else {
      lease = await acquireHostLease(home);
    }
    if (this.closing) {
      await lease?.release();
      return undefined;
    }
    this.lease = lease;
    if (lease) this.service = new ChatSessionService({
      home, lease, pageFor: (id) => this.pageFor(id),
      // The delegated view is never shown, so the page draws a frame only on input.
      inputDrivenFrames: true,
      ...(this.options.boundStop && { boundStop: this.stopAuthority(this.options.boundStop) }),
      ...(this.options.settleMs === undefined ? {} : { settleMs: this.options.settleMs }),
    });
    return this.service;
  }

  private assertOpen(): void {
    if (this.closing) throw new Error("chat_driver_closed");
  }

  /** The durable core checks an existing request before it asks for a page. */
  private async pageFor(id: string, permit?: AbortSignal): Promise<PagePort> {
    this.assertOpen();
    const submission = this.submitting?.id === id ? this.submitting.submission : undefined;
    // The core checks the account of a bound send before each input. A second check here would only repeat it.
    const checksAccount = !!submission?.requireAccountMatch && !permit;
    const checkAccount = async () => {
      const { accountMatch } = await this.pageStatus(submission?.expectedAccountId);
      this.assertOpen();
      if (accountMatch !== "match") {
        const denied = accountMatch === "mismatch" ? ACCOUNT_MISMATCH : ACCOUNT_UNKNOWN;
        this.deny(id, denied);
        throw Object.assign(new Error(denied.reason), { chatObservation: { phase: denied.phase, reason: denied.reason } });
      }
    };
    if (checksAccount || (!permit && submission && (submission.session.mode === "continue" || id.startsWith("goal-")))) {
      await checkAccount();
    }
    const page = await this.options.pageFor(id);
    this.assertOpen();
    const prior = submission?.previousMarker;
    const expectedUrl = submission?.session.mode === "continue" ? submission.session.chatUrl : undefined;
    const activity = this.activity;
    const denyPreviousTurn = (reason: "chat_previous_turn_changed" | "chat_previous_turn_unknown" | "chat_previous_draft_present" | "chat_conversation_length", action?: string) => {
      // The core can ask for confirmation after pressing the button. Its journal owns delivery then.
      if (action !== "confirm") this.deny(id, { delivery: "not_sent", phase: "blocked", reason });
      throw Object.assign(new Error(reason), { chatObservation: { phase: "blocked", reason } });
    };
    // The delegated view may be freshly created after a restart/power hold.
    // Only an empty view can be restored automatically. Never navigate away
    // from another live conversation (which may contain a user's draft).
    let restoring = false;
    if (prior && expectedUrl) {
      const currentUrl = await page.url();
      this.assertOpen();
      if (currentUrl !== expectedUrl) {
        if (currentUrl !== "" && currentUrl !== "about:blank") denyPreviousTurn("chat_previous_turn_changed");
        restoring = true;
      }
    }
    const assertActive = () => {
      this.assertOpen();
      if (permit?.aborted) throw new Error("chat_manual_action");
      page.assertActive?.();
      const approval = this.approving;
      if (approval?.id === id) {
        if (approval.expiresAtMs !== undefined && Date.now() >= approval.expiresAtMs) {
          throw new Error("chat_approval_expired");
        }
        if (approval.abort.signal.aborted) throw new Error("chat_stop_requested");
      }
    };
    return {
      assertActive,
      pickerFailure: (stage, reason) => page.pickerFailure?.(stage, reason),
      async evaluate<A, R>(fn: (args: A) => R, args: A): Promise<Awaited<R>> {
        assertActive();
        const input = args as { action?: string; marker?: string; expectedUrl?: string };
        if (checksAccount && ["focus", "prepare", "send"].includes(input?.action ?? "")) {
          await checkAccount();
          assertActive();
        }
        // Check the last user message again before inserting and confirming.
        // The core verifies the exact submitted draft and URL before clicking.
        if (prior && expectedUrl && ["focus", "prepare", "confirm", "send"].includes(input?.action ?? "")) {
          const startedAt = Date.now();
          const sample = await page.evaluate(sampleGoalPage, { marker: prior, url: expectedUrl });
          assertActive();
          if (!isGoalPageReadFresh(startedAt)) denyPreviousTurn("chat_previous_turn_unknown", input.action);
          if (sample?.roomMatch && sample.roomLimit && sample.draft !== true && input.action === "focus") {
            denyPreviousTurn("chat_conversation_length", input.action);
          }
          if (sample?.roomMatch && input.action === "focus" && sample.draft === true) {
            denyPreviousTurn("chat_previous_draft_present", input.action);
          }
          if (!sample?.roomMatch || (input.action === "focus" && sample.draft !== false)) {
            // The new document can have a composer before its transcript is
            // hydrated. Let the core's bounded readiness loop re-read it.
            // No text or click is permitted until the original marker matches.
            if (restoring && input.action === "focus" && sample?.draft === null && await page.url() === expectedUrl) {
              assertActive();
              return { ready: false, phase: "unknown", reason: "chat_previous_turn_unknown" } as Awaited<R>;
            }
            denyPreviousTurn("chat_previous_turn_changed", input.action);
          }
          if (restoring && input.action === "focus") {
            // A cold view does not need debugger input to read the transcript.
            // Check for a restored draft before giving the page focus.
            await page.focus();
            assertActive();
            const focusedAt = Date.now();
            const focused = await page.evaluate(sampleGoalPage, { marker: prior, url: expectedUrl });
            assertActive();
            if (!isGoalPageReadFresh(focusedAt)) denyPreviousTurn("chat_previous_turn_unknown", input.action);
            if (focused?.roomMatch && focused.draft === true) denyPreviousTurn("chat_previous_draft_present", input.action);
            if (!focused?.roomMatch || focused.draft !== false) denyPreviousTurn("chat_previous_turn_changed", input.action);
            restoring = false;
          }
        }
        const observedAt = Date.now();
        const result = await page.evaluate<A, R>(fn, args);
        assertActive();
        if (id.startsWith("goal-") && input?.action === "observe" && input.marker && input.expectedUrl
          && CHAT_CONVERSATION.test(input.expectedUrl) && isGoalPageReadFresh(observedAt)) {
          const sample = await page.evaluate(sampleGoalPage, { marker: input.marker, url: input.expectedUrl }).catch(() => undefined);
          assertActive();
          if (typeof sample?.roomMatch === "boolean" && isGoalPageReadFresh(observedAt)) {
            if (!activity.has(id) && activity.size >= 128) activity.delete(activity.keys().next().value!);
            const entry = activity.get(id) ?? new GoalPageActivity();
            entry.record(input.marker, sample, observedAt);
            activity.set(id, entry);
          }
        }
        return result;
      },
      insertText(text) { assertActive(); return page.insertText(text); },
      focus() {
        assertActive();
        if (!restoring) return page.focus();
      },
      async load(url) {
        assertActive();
        if (prior && expectedUrl) {
          const currentUrl = await page.url();
          assertActive();
          if (url !== expectedUrl || !restoring || (currentUrl !== "" && currentUrl !== "about:blank")) {
            denyPreviousTurn("chat_previous_turn_changed");
          }
        }
        await page.load(url);
        assertActive();
      },
      url() { assertActive(); return page.url(); },
      ...(page.cdp && { cdp: guardedCdp(page.cdp, assertActive, submission?.requireAccountMatch ? checkAccount : undefined) }),
    };
  }

  private run<T>(action: () => Promise<T>): Promise<T> {
    const result = this.serial.then(action);
    this.serial = result.then(() => undefined, () => undefined);
    return result;
  }
}
