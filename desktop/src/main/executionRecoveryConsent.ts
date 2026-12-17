import type { BrowserWindow, MessageBoxOptions, MessageBoxReturnValue } from "electron";

export const EXECUTION_RECOVERY_PURPOSE = "execution_metadata_after_disconnect_v1" as const;
const MAX_APPROVAL_MS = 15 * 60_000;
const MAX_PROMPT_MS = 2 * 60_000;
const MAX_LOOKUP_MS = 10_000;

// The selector is not proof. The main-owned resolver must independently verify the current
// WebHost/account, prior admission, exact attempt/generation, and paired Windows process.
export type ExecutionRecoverySelector = Readonly<{ executionId: string }>;
export type PreparedExecutionRecovery = Readonly<{
  purpose: typeof EXECUTION_RECOVERY_PURPOSE;
  platform: "windows_local";
  candidateId: string;
  basisDigest: string;
  // The trusted issuer never reuses this epoch after withdrawal, even if the same scope is restored.
  authorizationEpoch: string;
  executionId: string;
  generation: number;
  accountHint: string;
  pairedDeviceHint: string;
  expiresAtMs: number;
}>;

export interface ExecutionRecoveryOwner {
  // Bound to this app-owned BrowserWindow and its original native lifetime, not to a Chat event.
  readonly closed: AbortSignal;
  isCurrent(): boolean;
  show(options: MessageBoxOptions): Promise<MessageBoxReturnValue>;
}

type ResolveCurrent = (
  selector: ExecutionRecoverySelector,
  signal: AbortSignal,
) => Promise<PreparedExecutionRecovery | undefined>;

const nativeChoice: unique symbol = Symbol("akra.native.execution-recovery");
export type NativeExecutionRecoveryChoice = Readonly<{ [nativeChoice]: true }>;

// Display only. This is not an issue confirmation, a bridge credential, or an issuer.
export function nativeExecutionRecoveryOwner(
  window: BrowserWindow,
  closed: AbortSignal,
  appOwnsWindow: () => boolean,
  showMessageBox: (window: BrowserWindow, options: MessageBoxOptions) => Promise<MessageBoxReturnValue>,
): ExecutionRecoveryOwner {
  return {
    closed,
    isCurrent: () => !closed.aborted && !window.isDestroyed() && appOwnsWindow(),
    show: (options) => showMessageBox(window, options),
  };
}

function currentCandidate(
  selector: ExecutionRecoverySelector,
  input: PreparedExecutionRecovery | undefined,
  nowMs: number,
): PreparedExecutionRecovery | undefined {
  if (!input || typeof selector.executionId !== "string"
    || typeof input.candidateId !== "string" || typeof input.basisDigest !== "string"
    || typeof input.authorizationEpoch !== "string" || !/^[A-Za-z0-9_-]{16,128}$/.test(input.authorizationEpoch)
    || typeof input.accountHint !== "string" || !/^[A-Za-z0-9]{4,12}$/.test(input.accountHint)
    || typeof input.pairedDeviceHint !== "string" || !/^[A-Za-z0-9]{4,12}$/.test(input.pairedDeviceHint)
    || input.purpose !== EXECUTION_RECOVERY_PURPOSE || input.platform !== "windows_local"
    || !/^[A-Za-z0-9_-]{8,128}$/.test(selector.executionId) || input.executionId !== selector.executionId
    || !/^[A-Za-z0-9_-]{16,128}$/.test(input.candidateId) || !/^[a-f0-9]{64}$/.test(input.basisDigest)
    || !Number.isSafeInteger(input.generation) || input.generation < 1
    || !Number.isSafeInteger(nowMs) || !Number.isSafeInteger(input.expiresAtMs)
    || input.expiresAtMs <= nowMs || input.expiresAtMs - nowMs > MAX_APPROVAL_MS) return;
  // Snapshot only the allowlisted fields. A mutable resolver object can't change the prompt's basis.
  const {
    purpose, platform, executionId, candidateId, basisDigest, authorizationEpoch, generation,
    expiresAtMs, accountHint, pairedDeviceHint,
  } = input;
  return Object.freeze({
    purpose, platform, executionId, candidateId, basisDigest, authorizationEpoch, generation,
    expiresAtMs, accountHint, pairedDeviceHint,
  });
}

function sameCandidate(a: PreparedExecutionRecovery, b: PreparedExecutionRecovery): boolean {
  return a.purpose === b.purpose && a.platform === b.platform
    && a.candidateId === b.candidateId && a.basisDigest === b.basisDigest
    && a.authorizationEpoch === b.authorizationEpoch
    && a.executionId === b.executionId && a.generation === b.generation && a.expiresAtMs === b.expiresAtMs
    && a.accountHint === b.accountHint && a.pairedDeviceHint === b.pairedDeviceHint;
}

// Bound the caller's wait even if a resolver or platform dialog ignores cancellation.
// A later settlement only reaches its own settled wrapper; it cannot publish a choice.
function within<T>(
  owner: AbortSignal,
  budgetMs: number,
  operation: (signal: AbortSignal) => Promise<T>,
): Promise<T | undefined> {
  if (owner.aborted || !(budgetMs > 0)) return Promise.resolve(undefined);
  const timeout = new AbortController();
  const signal = AbortSignal.any([owner, timeout.signal]);
  const deadline = performance.now() + budgetMs;
  return new Promise((resolve) => {
    let settled = false;
    function finish(value?: T): void {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      signal.removeEventListener("abort", abort);
      if (performance.now() >= deadline) timeout.abort();
      resolve(signal.aborted ? undefined : value);
    }
    const abort = () => finish();
    const timer = setTimeout(() => timeout.abort(), budgetMs);
    signal.addEventListener("abort", abort, { once: true });
    Promise.resolve().then(() =>
      signal.aborted || performance.now() >= deadline ? undefined : operation(signal)).then(finish, abort);
  });
}

interface CheckedChoice {
  candidate: PreparedExecutionRecovery;
  acceptedAt: number;
  lifetime: AbortSignal;
}

export class ExecutionRecoveryConsent {
  readonly #choices = new WeakMap<NativeExecutionRecoveryChoice, CheckedChoice>();
  #activePrompt: symbol | undefined;

  constructor(
    private readonly owner: ExecutionRecoveryOwner,
    private readonly resolveCurrent: ResolveCurrent,
    private readonly nowMs: () => number = Date.now,
    private readonly localPlatform: NodeJS.Platform = process.platform,
  ) {}

  async request(selection: ExecutionRecoverySelector): Promise<NativeExecutionRecoveryChoice | undefined> {
    if (this.localPlatform !== "win32" || this.#activePrompt
      || this.owner.closed.aborted || !this.owner.isCurrent()) return;
    const selector = Object.freeze({ executionId: selection.executionId });
    const activePrompt = Symbol();
    this.#activePrompt = activePrompt;
    try {
      const selected = await within(this.owner.closed, MAX_PROMPT_MS, (signal) => this.#ask(selector, signal));
      if (!selected || this.#activePrompt !== activePrompt || selected.lifetime.aborted || !this.owner.isCurrent()) return;
      const now = this.nowMs();
      if (now < selected.acceptedAt || !currentCandidate(selector, selected.candidate, now)) return;
      const choice: NativeExecutionRecoveryChoice = Object.freeze({ [nativeChoice]: true as const });
      this.#choices.set(choice, selected);
      return choice;
    } finally {
      if (this.#activePrompt === activePrompt) this.#activePrompt = undefined;
    }
  }

  async #ask(selector: ExecutionRecoverySelector, pending: AbortSignal): Promise<CheckedChoice | undefined> {
    const initial = await within(pending, MAX_LOOKUP_MS, (signal) => this.resolveCurrent(selector, signal));
    const openedAt = this.nowMs();
    const prepared = currentCandidate(selector, initial, openedAt);
    if (!prepared || pending.aborted || !this.owner.isCurrent()) return;
    const remainingMs = prepared.expiresAtMs - openedAt;
    const lifetime = AbortSignal.any([this.owner.closed, AbortSignal.timeout(remainingMs)]);
    const scope = AbortSignal.any([pending, lifetime]);
    const shownLabel = prepared.executionId.slice(-12);
    const minutes = Math.ceil(remainingMs / 60_000);
    const answer = await within(scope, remainingMs, async (signal) => {
      if (!this.owner.isCurrent()) return;
      return this.owner.show({
        type: "question",
        message: "채팅이나 관찰이 끊긴 뒤에도 이 실행의 상태를 읽도록 허용할까요?",
        detail: [
          `실행 ID 끝자리: ${shownLabel} (세대 ${prepared.generation})`,
          `확인된 계정: …${prepared.accountHint} / 이 Windows 장치에 연결된 터널: …${prepared.pairedDeviceHint}`,
          `이 허용은 지금부터 최대 ${minutes}분 내에 만료됩니다. 만료되거나 무효화되면 더 이상 조회할 수 없습니다.`,
          "같은 계정과 장치가 확인되는 동안 상태, 마지막 활동 시각 및 종료 확인 정보만 읽을 수 있습니다.",
          "실행 결과 본문, 파일 경로, 명령은 공유하지 않습니다. 새 실행, 취소 또는 재시도도 할 수 없습니다.",
        ].join("\n"),
        buttons: ["이 실행의 상태 읽기 허용", "취소"],
        defaultId: 1,
        cancelId: 1,
        noLink: true,
        signal,
      });
    });
    if (answer?.response !== 0 || scope.aborted || !this.owner.isCurrent()) return;
    const current = await within(scope, this.#lookupBudget(prepared), (signal) => this.resolveCurrent(selector, signal));
    const now = this.nowMs();
    const rechecked = currentCandidate(selector, current, now);
    if (!rechecked || now < openedAt || !sameCandidate(prepared, rechecked)
      || scope.aborted || !this.owner.isCurrent()) return;
    return { candidate: prepared, acceptedAt: now, lifetime };
  }

  #lookupBudget(candidate: PreparedExecutionRecovery): number {
    return Math.min(MAX_LOOKUP_MS, candidate.expiresAtMs - this.nowMs());
  }

  // One-use, local-only handoff. Its consumer must still perform an atomic current-basis
  // comparison (including authorization epoch) before issuance; this is not wire authority.
  async take(choice: NativeExecutionRecoveryChoice): Promise<PreparedExecutionRecovery | undefined> {
    const selected = this.#choices.get(choice);
    this.#choices.delete(choice);
    if (!selected || selected.lifetime.aborted || !this.owner.isCurrent()) return;
    const selector = Object.freeze({ executionId: selected.candidate.executionId });
    const input = await within(selected.lifetime, this.#lookupBudget(selected.candidate), (signal) =>
      this.resolveCurrent(selector, signal));
    const now = this.nowMs();
    const rechecked = currentCandidate(selector, input, now);
    if (rechecked && now >= selected.acceptedAt && !selected.lifetime.aborted
      && this.owner.isCurrent() && sameCandidate(selected.candidate, rechecked)) return rechecked;
  }
}
