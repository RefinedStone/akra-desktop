import { CHAT_CONVERSATION, type DelegatedChatSession } from "../../shared/delegatedChat";
import { locale, t } from "../../shared/i18n";
import { KERNEL_METHOD } from "../kernel/protocol";
import type { DelegationActions, DelegationSummary } from "./DelegationPanel";
import { backendHint, delegationReasonHint, delegationWord } from "./delegationHints";

function hintField(hint: string | undefined) {
  return hint ? { hint } : {};
}

const STATE_LABELS = {
  queued: t("common.waiting"),
  dispatching: t("work.dispatching"),
  running: t("common.runningNow"),
  interrupted: t("common.stopped"),
  awaiting_human: t("work.awaitingHuman"),
  succeeded: t("common.done"),
  failed: t("common.failed"),
  cancelled: t("common.cancelled"),
  expired: t("work.expired"),
} as const;

interface Evidence { source: string; at: number; delivery: string; phase: string }
interface Attempt {
  id: string;
  backend: string;
  delivery: string;
  phase: string;
  reason?: string | null;
  recovery?: string;
  resumes?: number;
  observations: Evidence[];
}

interface DelegationRecord {
  id: string;
  state: keyof typeof STATE_LABELS;
  reason: string | null;
  delivery: string;
  phase: string;
  outcome_unknown: boolean;
  updated_at: number;
  instruction_preview?: string;
  current_backend?: string | null;
  requested_backend?: string;
  conversation_url?: string | null;
  session?: { mode: "new" } | { mode: "continue"; chat_url: string };
  can_cancel?: boolean;
  can_retry?: boolean;
  attempts?: Attempt[];
  fallbacks?: { from: string; to: string; reason: string; at: number }[];
}

interface BackendStatus {
  state: string;
  reason?: string | null;
  circuit?: string | null;
  account_match?: string | null;
  tunnel?: { host: boolean; readiness?: string; manual?: boolean; install?: string; connection?: string };
}

type Query =
  | { type: "delegations" | "delegation_backends" | "delegation_my_turn" }
  | { type: "delegation" | "delegation_result"; id: string };

type Command =
  | { type: "submit_delegation"; instruction: string; session: { mode: "new" } | { mode: "continue"; chat_url: string }; idempotency_key: string }
  | { type: "cancel_delegation" | "retry_delegation"; id: string };

interface CommandResponse {
  processed: boolean;
  result?: { type: "delegation_submitted" | "delegation_cancelled" | "delegation_retried"; delegation: DelegationRecord };
  rejection?: { message: string };
  failure?: string;
}

const backendName = (key: string) => key === "chatgpt_chat" ? "ChatGPT" : key === "codex_thread" ? "Codex" : key === "dot_room" ? "dot" : key;

/** 커널은 지시의 앞 200 자만 준다. */
const PREVIEW_CHARS = 200;

function summary(record: DelegationRecord): DelegationSummary {
  const preview = record.instruction_preview?.trim();
  return {
    id: record.id,
    label: preview ? preview + (preview.length >= PREVIEW_CHARS ? "…" : "") : t("work.delegationLabel", { id: record.id.slice(0, 12) }),
    status: STATE_LABELS[record.state] ?? record.state,
    backend: backendName(record.current_backend ?? record.requested_backend ?? "—"),
    updatedAt: record.updated_at,
  };
}

type KernelRequest = <T>(method: typeof KERNEL_METHOD.query | typeof KERNEL_METHOD.command, params: unknown) => Promise<T>;

export function delegationActions(request: KernelRequest, open: (url?: string) => Promise<boolean>,
  onManualClosed: DelegationActions["onManualClosed"]): DelegationActions {
  const read = <T>(query: Query) => request<T>(KERNEL_METHOD.query, { query });
  const run = async (command: Command, key: string) => {
    const response = await request<CommandResponse>(KERNEL_METHOD.command, { command, idempotency_key: key });
    if (response.rejection) throw new Error(delegationWord(response.rejection.message));
    if (response.failure) throw new Error(delegationWord(response.failure));
    const expected = command.type === "submit_delegation" ? "delegation_submitted"
      : command.type === "retry_delegation" ? "delegation_retried" : "delegation_cancelled";
    if (!response.processed || response.result?.type !== expected) throw new Error(t("work.delegationUnconfirmed"));
    return response.result.delegation;
  };
  return {
    onManualClosed,
    async accountStatus() {
      const response = await read<{ chatgpt_chat: BackendStatus }>({ type: "delegation_backends" });
      const chat = response.chatgpt_chat;
      if (chat.tunnel?.readiness === "login_required") return "login_required";
      if (chat.account_match === "mismatch") return "mismatch";
      if (chat.account_match === "match") return "match";
      return "unknown";
    },
    async jobs() {
      const [list, attention] = await Promise.all([
        read<{ type: "delegations"; delegations: DelegationRecord[] }>({ type: "delegations" }),
        read<{ type: "delegation_my_turn"; items: { id: string; reason: string }[] }>({ type: "delegation_my_turn" }),
      ]);
      return { jobs: list.delegations.map(summary), myTurn: attention.items };
    },
    async backends() {
      const backendAnswer = await read<{ type: "delegation_backends"; chatgpt_chat: BackendStatus; codex_thread?: BackendStatus; dot_room?: BackendStatus }>({ type: "delegation_backends" });
      const backends: [string, BackendStatus][] = [["chatgpt_chat", backendAnswer.chatgpt_chat]];
      if (backendAnswer.codex_thread) backends.push(["codex_thread", backendAnswer.codex_thread]);
      if (backendAnswer.dot_room) backends.push(["dot_room", backendAnswer.dot_room]);
      return backends.map(([key, value]) => ({
        name: backendName(key),
        status: value.tunnel?.readiness === "login_required" ? delegationWord("login_required")
          : value.account_match === "mismatch" ? delegationWord("mismatch") : delegationWord(value.state),
        needsLogin: value.tunnel?.readiness === "login_required" || value.account_match === "mismatch",
        ...hintField(backendHint(value.reason)),
        details: [value.reason, value.circuit === "closed" ? null : value.circuit, value.tunnel?.readiness, value.account_match,
          value.tunnel?.install && t("work.installState", { state: value.tunnel.install }), value.tunnel?.connection && t("work.connectionState", { state: value.tunnel.connection })].filter(
          (item): item is string => typeof item === "string" && item.length > 0,
        ).map(delegationWord),
      }));
    },
    async detail(id) {
      const { delegation } = await read<{ type: "delegation"; delegation: DelegationRecord | null }>({ type: "delegation", id });
      if (!delegation || delegation.id !== id) throw new Error(t("work.delegationMissing"));
      const { text } = await read<{ type: "delegation_result"; text: string | null }>({ type: "delegation_result", id });
      const url = delegation.conversation_url ?? (delegation.session?.mode === "continue" ? delegation.session.chat_url : undefined);
      return {
        ...summary(delegation),
        loginRequired: delegation.state === "awaiting_human" && delegation.reason === "login_required",
        canCancel: delegation.can_cancel === true,
        canRetry: delegation.can_retry === true,
        conversationUrl: url && CHAT_CONVERSATION.test(url) ? url : undefined,
        reason: [delegation.outcome_unknown ? t("work.deliveryUnknown") : null, delegation.reason && delegationWord(delegation.reason)].filter(Boolean).join(" "),
        ...hintField(delegationReasonHint(delegation.reason)),
        result: text ?? undefined,
        attempts: delegation.attempts?.map((item) => [
          backendName(item.backend), delegationWord(item.delivery), delegationWord(item.phase), item.reason && delegationWord(item.reason),
          item.recovery && item.recovery !== "none" && (item.resumes === undefined ? t("work.recovery", { state: delegationWord(item.recovery) }) : t("work.recoveryTimes", { state: delegationWord(item.recovery), count: item.resumes })),
        ].filter(Boolean).join(" · ")),
        fallbacks: delegation.fallbacks?.map(({ from, to, reason, at }) =>
          `${backendName(from)} → ${backendName(to)} · ${delegationWord(reason)} · ${new Date(at).toLocaleString(locale())}`,
        ),
        evidence: delegation.attempts?.flatMap((item) => item.observations.map((evidence) => ({
          source: delegationWord(evidence.source),
          observedAt: new Date(evidence.at).toISOString(),
          text: `${delegationWord(evidence.delivery)} · ${delegationWord(evidence.phase)}`,
        }))),
      };
    },
    async submit(instruction, session: DelegatedChatSession, key) {
      const target = session.mode === "new" ? session : { mode: session.mode, chat_url: session.chatUrl };
      return (await run({ type: "submit_delegation", instruction, session: target, idempotency_key: key }, key)).id;
    },
    async cancel(id) {
      await run({ type: "cancel_delegation", id }, crypto.randomUUID());
    },
    async retry(id, key) {
      return (await run({ type: "retry_delegation", id }, key)).id;
    },
    async openLogin(url) {
      if (!await open(url)) throw new Error(url ? t("work.chatNotOpened") : t("work.loginNotHere"));
    },
  };
}
