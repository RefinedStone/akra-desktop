// dot 대화의 화면 밖 논리이다: 보내기 허락("세션 한 번 허용", D-19), 시각과 상태 표시, 읽음. React 에 의존하지 않는다.
import type { ThrowsResult } from "../../shared/akraWork";
import { locale, t } from "../../shared/i18n";
import { GATEWAY_OFFLINE } from "../rpc/jsonRpcClient";

export const DOT_SEND_WARNING = t("views.dotSendWarning");

/** 이 앱을 켠 동안 사용자가 보내기를 허락한 dot 이다 ("세션 한 번 허용", D-19). 앱을 끄면 사라진다. */
const sendAllowedDots = new Set<string>();

/** 시험이 허락 상태를 지운다. */
export function resetDotSendPermissions(): void {
  sendAllowedDots.clear();
}

/** 보내기를 허락한다. 처음에는 경고를 보이고 사용자가 확인해야 허락한다. */
export async function allowDotSending(dotId: string, confirm: (message: string) => boolean | Promise<boolean>): Promise<boolean> {
  if (sendAllowedDots.has(dotId)) return true;
  if (!await confirm(DOT_SEND_WARNING)) return false;
  sendAllowedDots.add(dotId);
  return true;
}

/** 다른 창에서 이미 허락한 dot 을 적는다. 다시 묻지 않는다. */
export function markDotSendingAllowed(dotId: string): void {
  sendAllowedDots.add(dotId);
}

export function isDotSendingAllowed(dotId: string): boolean {
  return sendAllowedDots.has(dotId);
}

/** Akra 가 사용자의 이름으로 보낸 메시지의 id 이다. 방의 글만으로는 사람이 쓴 것과 구별되지 않는다. */
export function akraMessageIds({ throws }: ThrowsResult): ReadonlySet<string> {
  return new Set(throws.flatMap(({ attempt }) => attempt.throw?.messages.flatMap(({ sent }) => sent?.messageId ?? []) ?? []));
}

/** 보낸 뒤 dot 의 답을 기다리며 다시 읽는 간격이다. */
export const REPLY_POLL_MS = 2_000;
/** 답을 기다리는 가장 긴 시간이다. 지나면 멈추고, 사용자가 "새로 고침"으로 읽는다. 2026-11-14 실측한 답은 3~9초였다. */
export const REPLY_WAIT_LIMIT_MS = 45_000;

/** Gateway 가 읽는 최근 글의 수이다 (`cloud_dots.rs` 의 ROOM_MESSAGE_LIMIT). 이만큼 왔으면 앞의 글이 더 있을 수 있다. */
export const ROOM_MESSAGE_LIMIT = 30;

/** 한 번에 보내는 글의 상한이다 (`cloud_dots.rs` 의 MAX_MESSAGE_CHARS). Gateway 도 앞뒤의 빈 칸을 빼고 글자를 센다. */
export const MESSAGE_CHAR_LIMIT = 8_000;

/** 글이 상한을 넘으면 얼마나 줄여야 하는지 말한다. 넘지 않으면 null 이다. */
export function tooLong(draft: string): string | null {
  const length = [...draft.trim()].length;
  return length > MESSAGE_CHAR_LIMIT ? t("views.dotTooLong", { limit: MESSAGE_CHAR_LIMIT.toLocaleString(locale()), over: (length - MESSAGE_CHAR_LIMIT).toLocaleString(locale()) }) : null;
}

/** 보내기가 실패했을 때의 말이다. 서비스가 거절했거나 연결이 없었을 때만 보내지 않았다고 한다. 그 밖에는 접수됐는지 모른다. */
export function sendFailure(reason: string): string {
  return reason === GATEWAY_OFFLINE || /\(HTTP 4\d\d\)/.test(reason)
    ? t("views.dotNotSent", { reason })
    : t("views.dotSendUnknown", { reason });
}

/** 말풍선 아래의 시각이다 (시:분). 읽을 수 없으면 빈 글자이다. */
export function messageClock(createdAt: string): string {
  const time = new Date(createdAt);
  return Number.isNaN(time.getTime()) ? "" : time.toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" });
}

/** 날짜 구분선의 글자이다. 같은 날의 메시지는 같은 글자가 된다. 읽을 수 없으면 빈 글자이다. */
export function dayLabel(createdAt: string, now: Date = new Date()): string {
  const time = new Date(createdAt);
  if (Number.isNaN(time.getTime())) return "";
  const startOfDay = (value: Date) => new Date(value.getFullYear(), value.getMonth(), value.getDate()).getTime();
  const days = Math.round((startOfDay(now) - startOfDay(time)) / 86_400_000);
  if (days === 0) return t("common.today");
  if (days === 1) return t("common.yesterday");
  return time.toLocaleDateString(locale(), { year: "numeric", month: "long", day: "numeric" });
}

/**
 * dot 이 읽은 내 마지막 메시지의 id 이다. 그 메시지 아래에 "읽음"을 보인다. dot 이 읽은 시각(`dotReadAt`) 이전에
 * 보낸 내 메시지 가운데 가장 새 것이다. 읽은 시각을 모르거나 그런 메시지가 없으면 null 이다.
 */
export function lastReadMessageId(messages: readonly { id: string; fromDot: boolean; createdAt: string }[], dotReadAt: string | null): string | null {
  const readAt = dotReadAt === null ? Number.NaN : Date.parse(dotReadAt);
  if (Number.isNaN(readAt)) return null;
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    const message = messages[index]!;
    if (!message.fromDot && Date.parse(message.createdAt) <= readAt) return message.id;
  }
  return null;
}

export interface DotStatusLine {
  text: string;
  /** 표시의 색이다: 일하는 중, 평소, 주의. */
  tone: "working" | "idle" | "muted";
}

/** 머리줄의 한 줄 상태이다. 실시간 상태가 있으면 그것이 먼저이고, 없으면 dot 목록의 상태를 쓴다. */
export function dotStatusLine(
  dot: { status: string; paused: boolean },
  live: { connected: boolean; working: boolean; activityLabel: string | null; usingComputer: boolean } | undefined,
): DotStatusLine {
  if (dot.paused) return { text: t("common.paused"), tone: "muted" };
  if (live?.connected && live.working) {
    const label = live.activityLabel?.trim();
    return { text: label ? `${label}…` : live.usingComputer ? t("views.dotComputer") : t("views.dotAnswering"), tone: "working" };
  }
  if (live?.connected) return { text: t("views.dotIdle"), tone: "idle" };
  // 실시간 통로가 없다. 대화는 읽을 수 있지만 답이 저절로 뜨지 않는다.
  return { text: t("views.dotOffline"), tone: "muted" };
}

/**
 * 저장된 초안이 방금 보낸 글과 같은지이다. 같을 때만 전송 뒤에 초안을 지운다. 전송 답을 기다리는 사이 사용자가 쓴
 * 다른 글은 보낸 글이 아니므로 남긴다.
 */
export function isSentDraft(storedDraft: string | undefined, sentText: string): boolean {
  return (storedDraft ?? "").trim() === sentText;
}

/** 새 메시지(중간 답 포함)와 턴 완료는 다르다. 연결이 끊기면 bounded fallback을 새로 시작한다. */
export function nextDotReplyWait(
  waitingSince: number | null,
  before: { connected: boolean; working: boolean } | undefined,
  next: { connected: boolean; working: boolean },
  now: number,
): number | null {
  if (!next.connected && before?.connected && before.working) return now;
  if (next.connected && !next.working && before?.working) return null;
  return waitingSince;
}
