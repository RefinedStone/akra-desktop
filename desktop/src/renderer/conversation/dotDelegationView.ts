// plan 43 의 고른 시안 A (대화 카드) 를 제품으로 옮긴 값 층이다 (plan 44 R3). 컴포넌트는 이 값만 받는다.
// 화면은 데이터로 켠다 (R4): Gateway 가 `dot_room` 상태를 주지 않으면 아무것도 그리지 않는다.
import { KERNEL_METHOD, type Delegation, type DotBackendStatus, type DotUsage, type KernelCommand, type KernelQuery } from "../../shared/kernel-protocol/generated";
import { delegationReasonHint } from "../work/delegationHints";
import type { TurnView } from "./transcript";

/** 대화 위의 dot 줄이다. */
export interface DotBarView {
  readonly ready: boolean;
  readonly label: string;
  /** 줄 옆의 설명이다. 맡길 수 없으면 그 까닭이다. */
  readonly note: string | null;
  readonly canSend: boolean;
}

/** 대화 끝의 카드이다. */
export interface DotCardView {
  readonly tone: "working" | "result" | "blocked" | "ended";
  readonly badge: string;
  /** dot 이름과 보낸 때이다. */
  readonly meta: string;
  readonly message: string | null;
  readonly usage: string | null;
  /** kernel 이 다시 맡길 수 있다고 한 끝난 위임이다 (`can_retry`). */
  readonly canRetry: boolean;
  /** 보내지 않고 멈춘 위임이다. 취소하면 dot 줄에서 지금 계정으로 새로 맡길 수 있다. */
  readonly canCancel: boolean;
}

const TERMINAL = new Set(["succeeded", "failed", "cancelled", "expired"]);
const ENDED: Record<string, string> = { failed: "실패", cancelled: "취소됨", expired: "기한 만료", interrupted: "중단됨" };
const BACKEND_NOTES: Record<string, string> = {
  dot_backend_disabled: "이 저장소에서 dot 위임이 꺼져 있습니다.",
  dot_missing: "정책이 고른 dot 을 찾지 못했습니다.",
  dot_inactive: "dot 이 켜져 있지 않습니다.",
  dot_paused: "dot 이 멈춰 있습니다. dot 앱에서 다시 켜세요.",
  dot_room_missing: "dot 의 메시지 방이 없습니다.",
  dots_unavailable: "dot 목록을 읽지 못했습니다.",
};

/** kernel 의 거절을 사람이 읽을 문장으로 바꾼다. 모르는 값은 그대로 둔다. */
export function failureText(message: string): string {
  if (message === "budget_exhausted") return "지금은 더 맡길 수 없습니다. 앞의 일을 아직 멈추는 중이거나 오늘 맡길 수 있는 수를 다 썼습니다.";
  if (message === "backend_not_in_route") return "이 저장소의 위임 경로에 dot 이 없습니다.";
  return message;
}

/** 끝난 위임인가이다. */
export function settled(delegation: Delegation): boolean {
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

/** 이 대화에서 맡긴 위임 중 마지막 것이다. */
export function threadDelegation(delegations: readonly Delegation[], threadId: string): Delegation | null {
  let last: Delegation | null = null;
  for (const delegation of delegations) {
    if (delegation.source_thread_id === threadId && (!last || delegation.created_at > last.created_at)) last = delegation;
  }
  return last;
}

/** 대화의 마지막 사용자 요청이다. dot 에 맡기는 글이다. */
export function lastRequest(turns: readonly TurnView[]): string | null {
  for (let turn = turns.length - 1; turn >= 0; turn -= 1) {
    const items = turns[turn]!.items;
    for (let index = items.length - 1; index >= 0; index -= 1) {
      const item = items[index]!;
      if (item.type !== "userMessage") continue;
      const text = item.content.map((part) => (part.type === "text" ? part.text : "")).join("\n").trim();
      if (text) return text;
    }
  }
  return null;
}

const accountMismatch = (delegation: Delegation | null) =>
  delegation?.state === "awaiting_human" && delegation.reason === "dot_account_mismatch";

/** dot 줄의 값이다. 상태가 없거나, 꺼져 있고 이 대화에 맡긴 일도 없으면 줄이 없다. */
export function dotBarView(status: DotBackendStatus | null, delegation: Delegation | null, request: string | null): DotBarView | null {
  if (!status || (status.reason === "dot_backend_disabled" && !delegation)) return null;
  const name = status.name ?? "dot";
  if (accountMismatch(delegation)) {
    return { ready: false, label: "dot · 계정이 다름", note: "맡긴 일을 보내지 않았습니다. 대화 끝의 카드를 보세요.", canSend: false };
  }
  const held = status.circuit === "open";
  const ready = status.state === "ready" && !held;
  const busy = delegation !== null && !settled(delegation);
  return {
    ready,
    label: ready ? `dot · ${name} 준비됨` : held ? `dot · ${name} 멈춤` : `dot · ${name} 쓸 수 없음`,
    note: held ? "dot 위임을 잠시 멈췄습니다. 확인 목록을 보세요."
      : !ready ? BACKEND_NOTES[status.reason ?? ""] ?? status.reason ?? null
      : busy ? null
      : request ? "대화의 마지막 요청을 dot 에 보냅니다. dot 이 일을 나누어 합니다."
      : "보낼 요청이 없습니다. 먼저 대화에 요청을 쓰세요.",
    canSend: ready && !busy && request !== null,
  };
}

/** 화면의 시각이다. 시험은 시간대를 정한다. */
export function clock(ms: number, timeZone?: string): string {
  return new Date(ms).toLocaleTimeString("ko-KR", { hour: "2-digit", minute: "2-digit", hour12: false, timeZone });
}

/** 계정 사용량 변화의 글이다 (plan 43 §5.5). 재지 않았으면 없다. */
export function usageText(usage: DotUsage | null | undefined): string | null {
  if (!usage) return null;
  if (usage.points === null || usage.points === undefined) return "계정 사용량 변화를 잴 수 없었습니다";
  return `계정 사용량 +${usage.points}%p`;
}

/** 대화 끝 카드의 값이다. 보내지 않은 위임(`not_sent`)은 맡긴 때를 보낸 때로 쓰지 않는다. */
export function dotCardView(delegation: Delegation, name: string, timeZone?: string): DotCardView {
  const sent = delegation.delivery === "not_sent" ? `${clock(delegation.created_at, timeZone)} 맡김 · 보내지 않음` : `${clock(delegation.created_at, timeZone)} 보냄`;
  const card = { meta: `${name} · ${sent}`, usage: null, canRetry: delegation.can_retry === true, canCancel: false };
  if (delegation.state === "succeeded") {
    return { ...card, tone: "result", badge: "결과 도착", message: null, usage: usageText(delegation.dot_usage) };
  }
  if (delegation.state === "awaiting_human") {
    // kernel 은 멈춘 위임을 다시 맡기지 않는다 (`can_retry` 는 끝난 위임만). 취소한 뒤 dot 줄에서 새로 맡긴다.
    const hint = delegationReasonHint(delegation.reason) ?? "dot 위임을 사람이 확인해야 합니다.";
    const next = accountMismatch(delegation) ? " 취소한 뒤 dot 줄에서 다시 맡기면 지금 계정으로 보냅니다." : "";
    return { ...card, tone: "blocked", badge: "확인 필요", message: hint + next, canCancel: delegation.can_cancel === true };
  }
  if (settled(delegation) || delegation.state === "interrupted") {
    return { ...card, tone: "ended", badge: ENDED[delegation.state] ?? delegation.state, message: delegation.reason ?? null };
  }
  const attention = delegation.reason === "dot_needs_attention";
  return {
    ...card,
    tone: "working",
    badge: attention ? "확인 필요" : "dot 이 일하는 중",
    message: attention ? "dot 이 오래 답하지 않습니다. dot 앱에서 확인하세요." : "dot 이 일을 받았습니다. 끝나면 결과가 이 자리에 옵니다.",
  };
}

type KernelRequest = <T>(method: typeof KERNEL_METHOD.query | typeof KERNEL_METHOD.command, params: unknown) => Promise<T>;

/** 대화의 dot 위임이 kernel 에 하는 일이다. 붙은 kernel 이 이 대화의 작업공간일 때만 준다. */
export interface DotActions {
  /** `dot_room` 상태이다 (`dot_backend`: Codex 를 띄우지 않는다). Gateway 가 주지 않으면 null 이다. */
  status(): Promise<DotBackendStatus | null>;
  find(threadId: string): Promise<Delegation | null>;
  read(id: string): Promise<Delegation | null>;
  result(id: string): Promise<string | null>;
  send(threadId: string, instruction: string): Promise<Delegation>;
  retry(id: string): Promise<Delegation>;
  cancel(id: string): Promise<Delegation>;
}

interface CommandResponse {
  processed: boolean;
  result?: { type: string; delegation: Delegation };
  rejection?: { message: string };
  failure?: string;
}

export function dotActions(request: KernelRequest): DotActions {
  const read = <T>(query: KernelQuery) => request<T>(KERNEL_METHOD.query, { query });
  const run = async (command: KernelCommand, key: string, expected: string) => {
    const response = await request<CommandResponse>(KERNEL_METHOD.command, { command, idempotency_key: key });
    if (response.rejection) throw new Error(response.rejection.message);
    if (response.failure) throw new Error(response.failure);
    if (!response.processed || response.result?.type !== expected) throw new Error("Gateway 에서 위임 요청의 결과를 확인할 수 없습니다.");
    return response.result.delegation;
  };
  return {
    async status() {
      return (await read<{ dot_room?: DotBackendStatus | null }>({ type: "dot_backend" })).dot_room ?? null;
    },
    async find(threadId) {
      return threadDelegation((await read<{ delegations: Delegation[] }>({ type: "delegations" })).delegations, threadId);
    },
    async read(id) {
      return (await read<{ delegation: Delegation | null }>({ type: "delegation", id })).delegation;
    },
    async result(id) {
      return (await read<{ text: string | null }>({ type: "delegation_result", id })).text;
    },
    send(threadId, instruction) {
      const key = crypto.randomUUID();
      return run({
        type: "submit_delegation", instruction, idempotency_key: key, session: { mode: "new" },
        source_thread_id: threadId, backend: "dot_room",
      }, key, "delegation_submitted");
    },
    retry(id) {
      return run({ type: "retry_delegation", id }, crypto.randomUUID(), "delegation_retried");
    },
    cancel(id) {
      return run({ type: "cancel_delegation", id }, crypto.randomUUID(), "delegation_cancelled");
    },
  };
}
