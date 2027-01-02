// plan 45 의 고른 시안 B (입력창에서 dot 에 보내기, 옆 패널 "dot 일") 의 값 층이다. 컴포넌트는 이 값만 받는다.
// 일 하나의 값 (`dotCardView`) 은 plan 43 의 대화 카드에서 왔다. 화면은 데이터로 켠다 (plan 44 R4): Gateway 가
// `dot_room` 상태를 주지 않으면 아무것도 그리지 않는다.
import { locale, t } from "../../shared/i18n";
import { KERNEL_METHOD, type Delegation, type DotBackendStatus, type DotSettings, type DotUsage, type KernelCommand, type KernelQuery } from "../../shared/kernel-protocol/generated";
import { delegationReasonHint } from "../work/delegationHints";

/** 옆 패널의 일 하나이다. */
export interface DotCardView {
  readonly tone: "queued" | "working" | "result" | "blocked" | "ended";
  readonly badge: string;
  /** dot 이름과 보낸 때이다. */
  readonly meta: string;
  readonly message: string | null;
  readonly usage: string | null;
  /** kernel 이 다시 맡길 수 있다고 한 끝난 위임이다 (`can_retry`). */
  readonly canRetry: boolean;
  /** 아직 보내지 않은 일이다 (줄의 일, 보내기 전에 멈춘 일). 보낸 일은 Akra 가 멈출 수 없다. */
  readonly canCancel: boolean;
  /** 고른 모델과 effort 이다. 고르지 않은 옛 일은 null 이다. */
  readonly settings: string | null;
  /** 다른 입구가 보낸 일의 표시이다 (Akra 턴의 Codex). */
  readonly origin: string | null;
}

const TERMINAL = new Set(["succeeded", "failed", "cancelled", "expired"]);
const ENDED: Record<string, string> = { failed: t("common.failed"), cancelled: t("common.cancelled"), expired: t("conversation.expired"), interrupted: t("common.stopped") };
const BACKEND_NOTES: Record<string, string> = {
  dot_backend_disabled: t("conversation.dotDisabled"),
  dot_missing: t("conversation.dotMissing"),
  dot_inactive: t("conversation.dotInactive"),
  dot_paused: t("conversation.dotPaused"),
  dot_room_missing: t("conversation.dotNoRoom"),
  dots_unavailable: t("conversation.dotsUnavailable"),
};

/** kernel 의 거절을 사람이 읽을 문장으로 바꾼다. 모르는 값은 그대로 둔다. */
export function failureText(message: string): string {
  if (message === "budget_exhausted") return t("conversation.dotBusy");
  if (message === "backend_not_in_route") return t("conversation.dotNotInRoute");
  if (message === "dot_target_changed") return t("conversation.dotSettingsChanged");
  if (message === "dot_settings_not_allowed") return t("conversation.dotNotAllowed");
  if (message === "already_sent") return t("conversation.dotAlreadySent");
  return message;
}

/** 끝난 위임인가이다. */
function settled(delegation: Delegation): boolean {
  return TERMINAL.has(delegation.state);
}

/** 성공을 저장한 뒤 kernel 이 사용량 변화를 따로 적는다 (plan 43 §5.5). 그 기록을 이만큼 기다린다. */
const USAGE_WAIT_MS = 60_000;

/** 다시 읽을 위임인가이다: 끝나지 않았거나, 성공한 뒤 사용량 기록을 아직 기다린다. */
export function watching(delegation: Delegation, now: number): boolean {
  if (!settled(delegation)) return true;
  return delegation.state === "succeeded" && delegation.dot_usage == null && now - delegation.updated_at < USAGE_WAIT_MS;
}

/** dot 을 지금 쓸 수 없는가이다. 켜지거나 회로가 끝나면 단추가 다시 켜지도록 상태를 다시 읽는다. */
export function unusable(status: DotBackendStatus | null): boolean {
  return status !== null && (status.state !== "ready" || status.circuit === "open");
}

const accountMismatch = (delegation: Delegation) =>
  delegation.state === "awaiting_human" && delegation.reason === "dot_account_mismatch";

/** "dot 에 보내기" 의 값이다. 상태가 없거나, 꺼져 있고 이 대화에 맡긴 일도 없으면 단추가 없다. */
export interface DotSendView {
  readonly name: string;
  /** 보낼 수 없는 까닭이다. 보낼 수 있으면 null 이다. */
  readonly blocked: string | null;
  /** 끝나지 않은 일이 있다: 새 일은 줄에 선다. */
  readonly queues: boolean;
  /** 고를 값이다. 하나뿐인 칸은 보이지 않는다. 정책이 목록을 주지 않으면 null 이다 (기본값으로 보낸다). */
  readonly models: readonly string[];
  readonly efforts: readonly string[];
  readonly initial: DotSettings | null;
}

export function dotSendView(status: DotBackendStatus | null, jobs: readonly Delegation[]): DotSendView | null {
  if (!status || (status.reason === "dot_backend_disabled" && jobs.length === 0)) return null;
  const held = status.circuit === "open";
  const choices = status.choices ?? null;
  return {
    name: status.name ?? "dot",
    blocked: held ? t("conversation.dotHeld")
      : status.state !== "ready" ? BACKEND_NOTES[status.reason ?? ""] ?? status.reason ?? t("conversation.dotUnusable")
      : null,
    queues: jobs.some((job) => !settled(job)),
    models: choices && choices.models.length > 1 ? choices.models : [],
    efforts: choices && choices.efforts.length > 1 ? choices.efforts : [],
    initial: choices ? { model: choices.default_model, effort: choices.default_effort } : null,
  };
}

/** 입력창 위 줄의 글이다: "dot 일 2 · 진행 1 · 결과 1". 일이 없으면 줄이 없다. */
export function dotCountText(jobs: readonly Delegation[]): string | null {
  if (jobs.length === 0) return null;
  const count = (states: readonly string[]) => jobs.filter((job) => states.includes(job.state)).length;
  const parts = ([[t("conversation.dotRunning"), ["running"]], [t("conversation.dotQueued"), ["queued"]], [t("conversation.dotToCheck"), ["awaiting_human"]], [t("conversation.dotResults"), ["succeeded"]]] as const)
    .map(([label, states]) => [label, count(states)] as const)
    .filter(([, n]) => n !== 0)
    .map(([label, n]) => `${label} ${n}`);
  return [t("conversation.dotJobCount", { count: jobs.length }), ...parts].join(" · ");
}

/** kernel 이 한 번에 주는 일의 수이다. 이만큼 오면 앞 페이지가 더 있을 수 있다. */
export const DOT_JOBS_PAGE = 100;

/**
 * 이 대화의 일을 `pages` 페이지만큼 처음부터 읽는다. 늘 통째로 읽으므로, 새 일이 앞 페이지로 밀어낸 일이나 앞 페이지에서
 * 바뀐 일도 그대로 보인다. 같은 일은 한 번만 둔다.
 */
export async function readJobs(actions: Pick<DotActions, "list">, threadId: string, pages: number, size = DOT_JOBS_PAGE)
  : Promise<{ jobs: Delegation[]; more: boolean }> {
  let page = await actions.list(threadId);
  const jobs = [...page];
  for (let read = 1; read < pages && page.length >= size; read += 1) {
    page = await actions.list(threadId, jobs.at(-1)!.id);
    jobs.push(...page);
  }
  const seen = new Set<string>();
  return { jobs: jobs.filter((job) => !seen.has(job.id) && seen.add(job.id)), more: page.length >= size };
}

/** 화면의 시각이다. 시험은 시간대를 정한다. */
function clock(ms: number, timeZone?: string): string {
  return new Date(ms).toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit", hourCycle: "h23", timeZone });
}

/** 계정 사용량 변화의 글이다 (plan 43 §5.5). 재지 않았으면 없다. */
export function usageText(usage: DotUsage | null | undefined): string | null {
  if (!usage) return null;
  if (usage.points === null || usage.points === undefined) return t("conversation.dotUsageUnknown");
  return t("conversation.dotUsage", { points: usage.points });
}

/** 옆 패널의 일 하나의 값이다. 보내지 않은 위임(`not_sent`)은 맡긴 때를 보낸 때로 쓰지 않는다. */
export function dotCardView(delegation: Delegation, name: string, timeZone?: string): DotCardView {
  const sent = delegation.delivery === "not_sent" ? t("conversation.dotNotSent", { time: clock(delegation.created_at, timeZone) }) : t("conversation.dotSent", { time: clock(delegation.created_at, timeZone) });
  const chosen = delegation.dot_settings;
  const card = {
    meta: `${name} · ${sent}`, usage: null, canRetry: delegation.can_retry === true,
    canCancel: !settled(delegation) && delegation.delivery === "not_sent" && delegation.can_cancel === true,
    settings: chosen ? [chosen.model, chosen.effort && `effort ${chosen.effort}`].filter(Boolean).join(" · ") || null : null,
    origin: delegation.origin === "agent_turn" ? t("conversation.dotFromCodex") : null,
  };
  if (delegation.state === "succeeded") {
    return { ...card, tone: "result", badge: t("conversation.dotResultHere"), message: null, usage: usageText(delegation.dot_usage) };
  }
  if (delegation.state === "queued") {
    return { ...card, tone: "queued", badge: t("conversation.dotInQueue"), message: t("conversation.dotInQueueHint") };
  }
  if (delegation.state === "awaiting_human") {
    // kernel 은 멈춘 위임을 다시 맡기지 않는다 (`can_retry` 는 끝난 위임만). 취소한 뒤 입력창에서 새로 보낸다.
    const hint = delegationReasonHint(delegation.reason) ?? t("conversation.dotNeedsPerson");
    const next = accountMismatch(delegation) && t("conversation.dotCancelResend");
    return { ...card, tone: "blocked", badge: t("common.needsCheck"), message: [hint, next].filter(Boolean).join(" ") };
  }
  if (settled(delegation) || delegation.state === "interrupted") {
    return { ...card, tone: "ended", badge: ENDED[delegation.state] ?? delegation.state, message: delegation.reason ?? null };
  }
  const attention = delegation.reason === "dot_needs_attention";
  return {
    ...card,
    tone: "working",
    badge: attention ? t("common.needsCheck") : t("conversation.dotWorking"),
    message: attention ? t("conversation.dotSilent")
      : t("conversation.dotSplits"),
  };
}

type KernelRequest = <T>(method: typeof KERNEL_METHOD.query | typeof KERNEL_METHOD.command, params: unknown) => Promise<T>;

/** 대화의 dot 위임이 kernel 에 하는 일이다. 붙은 kernel 이 이 대화의 작업공간일 때만 준다. */
export interface DotActions {
  /** `dot_room` 상태이다 (`dot_backend`: Codex 를 띄우지 않는다). Gateway 가 주지 않으면 null 이다. */
  status(): Promise<DotBackendStatus | null>;
  /** 이 대화의 dot 일이다. 새것부터 100 건이고, `beforeId` 를 주면 그 일보다 앞의 것이다. */
  list(threadId: string, beforeId?: string): Promise<Delegation[]>;
  result(id: string): Promise<string | null>;
  /**
   * `target` 은 사람이 본 dot 의 판이다. 그 사이에 정책이 dot 을 바꿨으면 kernel 이 받지 않는다. 실패한 뒤 같은 값으로
   * 다시 보내면 같은 일이다: 첫 요청이 접수되었고 답만 잃었으면 kernel 이 그 일을 돌려준다.
   */
  send(threadId: string, instruction: string, settings: DotSettings | null, target: string | null): Promise<Delegation>;
  retry(id: string): Promise<Delegation>;
  /** 보내지 않은 일만 취소한다. 보내기가 먼저 시작되었으면 `refused` 가 `already_sent` 이다. */
  cancel(id: string): Promise<{ delegation: Delegation; refused: string | null }>;
}

interface CommandResponse {
  processed: boolean;
  result?: { type: string; delegation: Delegation; refused?: string | null };
  rejection?: { message: string };
  failure?: string;
}

export function dotActions(request: KernelRequest): DotActions {
  const read = <T>(query: KernelQuery) => request<T>(KERNEL_METHOD.query, { query });
  const run = async (command: KernelCommand, key: string, expected: string) => {
    const response = await request<CommandResponse>(KERNEL_METHOD.command, { command, idempotency_key: key });
    if (response.rejection) throw new Error(response.rejection.message);
    if (response.failure) throw new Error(response.failure);
    if (!response.processed || response.result?.type !== expected) throw new Error(t("conversation.delegationUnknown"));
    return response.result;
  };
  /** 접수를 확인하지 못한 요청의 키이다. 그사이에 다른 대화에서 보낸 요청이 앞의 키를 지우지 않게 요청마다 둔다. */
  const unconfirmed = new Map<string, string>();
  return {
    async status() {
      return (await read<{ dot_room?: DotBackendStatus | null }>({ type: "dot_backend" })).dot_room ?? null;
    },
    async list(threadId, beforeId) {
      const query: KernelQuery = { type: "delegations", source_thread_id: threadId, backend: "dot_room", ...(beforeId ? { before_id: beforeId } : {}) };
      return (await read<{ delegations: Delegation[] }>(query)).delegations;
    },
    async result(id) {
      return (await read<{ text: string | null }>({ type: "delegation_result", id })).text;
    },
    async send(threadId, instruction, settings, target) {
      const input = JSON.stringify([threadId, instruction, settings, target]);
      const key = unconfirmed.get(input) ?? crypto.randomUUID();
      unconfirmed.set(input, key);
      const { delegation } = await run({
        type: "submit_delegation", instruction, idempotency_key: key, session: { mode: "new" },
        source_thread_id: threadId, backend: "dot_room",
        ...(settings ? { dot_settings: settings } : {}), ...(target ? { expected_dot_target: target } : {}),
      }, key, "delegation_submitted");
      unconfirmed.delete(input);
      return delegation;
    },
    async retry(id) {
      return (await run({ type: "retry_delegation", id }, crypto.randomUUID(), "delegation_retried")).delegation;
    },
    async cancel(id) {
      const result = await run({ type: "cancel_delegation", id, only_if_not_sent: true }, crypto.randomUUID(), "delegation_cancelled");
      return { delegation: result.delegation, refused: result.refused ?? null };
    },
  };
}
