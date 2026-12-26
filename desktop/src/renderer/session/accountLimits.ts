// 계정 사용 한도이다 (#2821). app-server 의 `account/rateLimits/read` 와 `account/rateLimits/updated` 를 그대로 보인다.
// 서버가 주지 않은 값은 0 으로 채우지 않는다: 창(window)이 없으면 그 줄을 보이지 않는다.
import { create } from "zustand";

import type { RateLimitSnapshot } from "../../shared/protocol/generated/v2/RateLimitSnapshot";
import type { RateLimitWindow } from "../../shared/protocol/generated/v2/RateLimitWindow";

export type AccountLimitsStatus = "unknown" | "unsupported" | "unavailable" | "ready";

export interface AccountLimitsState {
  status: AccountLimitsStatus;
  snapshot: RateLimitSnapshot | null;
}

export const useAccountLimits = create<AccountLimitsState>(() => ({ status: "unknown", snapshot: null }));

export const ACCOUNT_LIMITS_READ = "account/rateLimits/read";
const ACCOUNT_LIMITS_UPDATED = "account/rateLimits/updated";

function isSnapshot(value: unknown): value is RateLimitSnapshot {
  return value !== null && typeof value === "object" && "primary" in value && "secondary" in value;
}

/** 읽기 응답을 반영한다. 모양이 맞지 않으면 "알 수 없음" 으로 둔다. */
export function applyAccountLimitsRead(response: unknown): void {
  const snapshot = response !== null && typeof response === "object" ? (response as { rateLimits?: unknown }).rateLimits : undefined;
  useAccountLimits.setState(isSnapshot(snapshot) ? { status: "ready", snapshot } : { status: "unavailable", snapshot: null });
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
    useAccountLimits.setState({ status: "ready", snapshot: { ...current, ...present } });
  }
  return true;
}

export function setAccountLimitsStatus(status: AccountLimitsStatus): void {
  useAccountLimits.setState({ status, snapshot: null });
}

/** 창 길이의 이름이다. 300분은 "5시간", 10080분은 "주간" 이다. */
export function windowLabel(window: RateLimitWindow): string {
  const minutes = window.windowDurationMins;
  if (minutes === null) return "한도";
  if (minutes === 10_080) return "주간";
  if (minutes % 1_440 === 0) return `${minutes / 1_440}일`;
  if (minutes % 60 === 0) return `${minutes / 60}시간`;
  return `${minutes}분`;
}

/** 초기화 시각이다. 하루 안이면 시각만, 그 뒤면 날짜도 쓴다. 서버가 주지 않았으면 null 이다. */
export function resetLabel(window: RateLimitWindow, now: Date = new Date()): string | null {
  if (window.resetsAt === null) return null;
  const at = new Date(window.resetsAt * 1_000);
  const time = at.toLocaleTimeString("ko-KR", { hour: "2-digit", minute: "2-digit" });
  return at.getTime() - now.getTime() < 86_400_000 ? time : `${at.toLocaleDateString("ko-KR", { month: "numeric", day: "numeric" })} ${time}`;
}

const isFull = (window: RateLimitWindow) => window.usedPercent >= 100;

/** 다 쓴 한도가 모두 풀리는 시각이다. 다 쓴 창이 없거나 시각을 모르거나 지났으면 null 이다. */
export function limitReleaseLabel(snapshot: RateLimitSnapshot | null, now: Date = new Date()): string | null {
  const last = limitWindows(snapshot).filter(isFull).sort((a, b) => (b.resetsAt ?? Infinity) - (a.resetsAt ?? Infinity))[0];
  return last && (last.resetsAt ?? 0) * 1_000 > now.getTime() ? resetLabel(last, now) : null;
}

/** 다 썼던 한도가 다시 열렸는지이다. */
export function limitReopened(now: AccountLimitsState, before: AccountLimitsState): boolean {
  return now.status === "ready" && limitWindows(before.snapshot).some(isFull) && !limitWindows(now.snapshot).some(isFull);
}

/** 서버가 새 창을 여는 시간이다. */
const RESET_MARGIN_MS = 2_000;
/** `setTimeout` 이 받는 가장 긴 시간이다. 넘으면 바로 울린다. */
const LONGEST_TIMER_MS = 2 ** 31 - 1;

/** 다음 초기화까지의 시간이다. 턴이 없으면 서버가 알리지 않으므로 그때 다시 읽는다. 시각을 모르거나 지났으면 null 이다. */
export function untilLimitReset(snapshot: RateLimitSnapshot | null, now = Date.now()): number | null {
  const waits = limitWindows(snapshot).flatMap(({ resetsAt }) => resetsAt === null ? [] : [resetsAt * 1_000 + RESET_MARGIN_MS - now]).filter((wait) => wait > 0);
  return waits.length > 0 ? Math.min(LONGEST_TIMER_MS, ...waits) : null;
}

/** 보일 창들이다. 서버가 준 것만이다. */
export function limitWindows(snapshot: RateLimitSnapshot | null): RateLimitWindow[] {
  return snapshot ? [snapshot.primary, snapshot.secondary].filter((window): window is RateLimitWindow => window !== null) : [];
}
