// 계정 사용 한도이다 (#2821). app-server 의 `account/rateLimits/read` 와 `account/rateLimits/updated` 를 그대로 보인다.
// 서버가 주지 않은 값은 0 으로 채우지 않는다: 창(window)이 없으면 그 줄을 보이지 않는다.
import { create } from "zustand";

import { locale, t } from "../../shared/i18n";
import type { ConsumeAccountRateLimitResetCreditOutcome } from "../../shared/protocol/generated/v2/ConsumeAccountRateLimitResetCreditOutcome";
import type { RateLimitSnapshot } from "../../shared/protocol/generated/v2/RateLimitSnapshot";
import type { RateLimitWindow } from "../../shared/protocol/generated/v2/RateLimitWindow";

export type AccountLimitsStatus = "unknown" | "unsupported" | "unavailable" | "ready";

export interface AccountLimitsState {
  status: AccountLimitsStatus;
  snapshot: RateLimitSnapshot | null;
  /** 마지막 읽기에서 서버가 사용을 허락했는지이다. 사용률로 짐작하지 않는다. 갱신 알림은 이 값을 주지 않는다. */
  allowed: boolean | null;
  accountId: string | null;
  /** 계정에 있는 초기화권의 수이다. 하나를 쓰면 다 쓴 한도가 바로 풀린다. */
  resets: number;
}

const NOT_READ = { snapshot: null, allowed: null, accountId: null, resets: 0 } as const;

export const useAccountLimits = create<AccountLimitsState>(() => ({ status: "unknown", ...NOT_READ }));

export const ACCOUNT_LIMITS_READ = "account/rateLimits/read";
const ACCOUNT_LIMITS_UPDATED = "account/rateLimits/updated";

function isSnapshot(value: unknown): value is RateLimitSnapshot {
  return value !== null && typeof value === "object" && "primary" in value && "secondary" in value;
}

/** 읽기 응답을 반영한다. 모양이 맞지 않으면 "알 수 없음" 으로 둔다. */
export function applyAccountLimitsRead(response: unknown): void {
  const { rateLimits: snapshot, ordinaryUsageAllowed: allowed, accountId, rateLimitResetCredits } =
    (response ?? {}) as { rateLimits?: unknown; ordinaryUsageAllowed?: unknown; accountId?: unknown; rateLimitResetCredits?: { availableCount?: unknown } | null };
  const resets = Number(rateLimitResetCredits?.availableCount);
  useAccountLimits.setState(isSnapshot(snapshot)
    ? { status: "ready", snapshot, allowed: typeof allowed === "boolean" ? allowed : null, accountId: typeof accountId === "string" ? accountId : null, resets: resets > 0 ? resets : 0 }
    : { status: "unavailable", ...NOT_READ });
}

/**
 * 갱신 알림을 반영한다. 다루는 알림이면 true 이다.
 * 읽기 응답의 버킷(`limitId`)과 같은 알림만 반영한다. 다른 버킷의 알림이 표시를 덮지 않게 한다.
 * 알림은 성긴 갱신이므로 null 이 아닌 값만 마지막 스냅샷에 합친다.
 */
export function applyAccountLimitsNotification(method: string, params: unknown): boolean {
  if (method !== ACCOUNT_LIMITS_UPDATED) return false;
  const update = params !== null && typeof params === "object" ? (params as { rateLimits?: unknown }).rateLimits : undefined;
  const current = useAccountLimits.getState().snapshot;
  if (isSnapshot(update) && current !== null && update.limitId === current.limitId) {
    const present = Object.fromEntries(Object.entries(update).filter(([, value]) => value !== null));
    useAccountLimits.setState({ status: "ready", snapshot: { ...current, ...present }, allowed: null });
  }
  return true;
}

export function setAccountLimitsStatus(status: AccountLimitsStatus): void {
  useAccountLimits.setState({ status, ...NOT_READ });
}

/** 창 길이의 이름이다. 300분은 "5시간", 10080분은 "주간" 이다. */
export function windowLabel(window: RateLimitWindow): string {
  const minutes = window.windowDurationMins;
  if (minutes === null) return t("session.limit");
  if (minutes === 10_080) return t("session.weekly");
  if (minutes % 1_440 === 0) return t("session.windowDays", { count: minutes / 1_440 });
  if (minutes % 60 === 0) return t("session.windowHours", { count: minutes / 60 });
  return t("session.windowMinutes", { count: minutes });
}

/** 초기화 시각이다. 하루 안이면 시각만, 그 뒤면 날짜도 쓴다. 서버가 주지 않았으면 null 이다. */
export function resetLabel(window: RateLimitWindow, now: Date = new Date()): string | null {
  if (window.resetsAt === null) return null;
  const at = new Date(window.resetsAt * 1_000);
  const time = at.toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" });
  return at.getTime() - now.getTime() < 86_400_000 ? time : `${at.toLocaleDateString(locale(), { month: "numeric", day: "numeric" })} ${time}`;
}

const isFull = (window: RateLimitWindow) => window.usedPercent >= 100;

export const limitUsedUp = (snapshot: RateLimitSnapshot | null): boolean => limitWindows(snapshot).some(isFull);

/** 지금 쓸 까닭이 있는 초기화권의 수이다. 한도가 남았으면 0 이다. */
export const usableResets = ({ snapshot, resets }: AccountLimitsState): number => limitUsedUp(snapshot) ? resets : 0;

/** 초기화를 부탁한 결과이다. 뒤의 둘은 보내지 않은 것이다. */
export type LimitResetOutcome = ConsumeAccountRateLimitResetCreditOutcome | "unread" | "accountChanged";

/** 다 쓴 한도가 모두 풀리는 시각이다. 다 쓴 창이 없거나 시각을 모르거나 지났으면 null 이다. */
export function limitReleaseLabel(snapshot: RateLimitSnapshot | null, now: Date = new Date()): string | null {
  const last = limitWindows(snapshot).filter(isFull).sort((a, b) => (b.resetsAt ?? Infinity) - (a.resetsAt ?? Infinity))[0];
  return last && (last.resetsAt ?? 0) * 1_000 > now.getTime() ? resetLabel(last, now) : null;
}

/** 다 썼던 한도가 다시 열렸는지이다. 같은 계정에서 서버가 사용을 허락한다고 답한 때만 그렇다. */
export function limitReopened(now: AccountLimitsState, before: AccountLimitsState): boolean {
  return now.allowed === true && now.accountId === before.accountId && limitUsedUp(before.snapshot) && !limitUsedUp(now.snapshot);
}

/** 서버가 새 창을 여는 시간이다. */
const RESET_MARGIN_MS = 2_000;
/** 초기화 뒤에도 옛 값이 오거나 읽지 못하면 이 간격으로, 이 시간까지만 다시 읽는다. */
const RESET_RETRY_MS = 60_000;
const RESET_RETRY_FOR_MS = 600_000;
/** `setTimeout` 은 시계보다 1 ms 쯤 먼저 울릴 수 있다. 이만큼 남았으면 초기화된 것으로 본다. */
const TIMER_EARLY_MS = 10;
/** `setTimeout` 이 받는 가장 긴 시간이다. 넘으면 바로 울린다. */
const LONGEST_TIMER_MS = 2 ** 31 - 1;

const resetWaits = (snapshot: RateLimitSnapshot | null, now: number) =>
  limitWindows(snapshot).flatMap(({ resetsAt }) => resetsAt === null ? [] : [resetsAt * 1_000 + RESET_MARGIN_MS - now]);

/** 막 초기화된 창의 옛 값을 아직 가지고 있다. */
export function limitResetPending(snapshot: RateLimitSnapshot | null, now = Date.now()): boolean {
  return resetWaits(snapshot, now).some((wait) => wait < TIMER_EARLY_MS && wait > -RESET_RETRY_FOR_MS);
}

/** 한도를 다시 읽을 때까지의 시간이다. 턴이 없으면 서버가 알리지 않으므로 초기화 때 읽는다. 다시 읽을 까닭이 없으면 null 이다. */
export function untilLimitReset(snapshot: RateLimitSnapshot | null, now = Date.now()): number | null {
  const waits = resetWaits(snapshot, now).filter((wait) => wait >= TIMER_EARLY_MS);
  if (limitResetPending(snapshot, now)) waits.push(RESET_RETRY_MS);
  return waits.length > 0 ? Math.min(LONGEST_TIMER_MS, ...waits) : null;
}

/** 보일 창들이다. 서버가 준 것만이다. */
export function limitWindows(snapshot: RateLimitSnapshot | null): RateLimitWindow[] {
  return snapshot ? [snapshot.primary, snapshot.secondary].filter((window): window is RateLimitWindow => window !== null) : [];
}
