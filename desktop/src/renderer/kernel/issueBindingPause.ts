import { t } from "../../shared/i18n";
import type { IssueAutomationAnswer, IssueBindingPauseReceiptRecord, IssueBindingPauseState, KernelCommand } from "./protocol";

export function bindingPauseControlLabel(state: IssueBindingPauseState | null | undefined): string {
  const current = state?.status === "ready" ? state : null;
  const pending = current?.pending;
  return pending ? pending.paused ? t("kernel.pausing") : t("kernel.resuming")
    : current ? current.paused ? t("kernel.pausedNow") : t("kernel.resumed") : t("kernel.pauseStateUnknown");
}

/** 정상이면 단추 하나로 충분하다. 멈췄거나, 바뀌는 중이거나, 상태를 모르면 알림으로 보인다. */
export function isBindingPauseQuiet(state: IssueBindingPauseState | null | undefined): boolean {
  return state == null || (state.status === "ready" && !state.paused && state.pending == null);
}

export function bindingPauseControlAction(
  state: IssueBindingPauseState | null | undefined,
  connected: boolean,
  busy: boolean,
  canChange: boolean,
): { label: string; disabled: boolean } {
  const current = state?.status === "ready" ? state : null;
  const pending = current?.pending;
  return {
    label: pending ? t("kernel.processing") : current?.paused ? t("kernel.resumeAutomation") : t("kernel.pauseAutomation"),
    disabled: !connected || busy || !current || pending != null || !canChange,
  };
}

type ObjectValue = Record<string, unknown>;
const record = (value: unknown): value is ObjectValue => value !== null && typeof value === "object" && !Array.isArray(value);
const revision = (value: unknown): value is number => typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
const identifier = (value: unknown, max: number): value is string => typeof value === "string" && value.length > 0
  && value.trim() === value && new TextEncoder().encode(value).length <= max && !/[\p{Cc}]/u.test(value);
// Persisted IssueAutomationBindingId keeps its exact text; only blank and NUL are invalid.
// New commands and receipts retain the stricter bounded identifier contract above.
const storedBindingId = (value: unknown): value is string => typeof value === "string"
  && /[^\p{White_Space}]/u.test(value) && !value.includes("\0");
const fields = (value: ObjectValue, allowed: readonly string[]) => Object.keys(value).every((key) => allowed.includes(key));

export function hasValidBindingPause(value: ObjectValue): boolean {
  const pause = value.binding_pause;
  if (pause == null) return true; // Older kernels do not expose binding controls.
  if (!record(pause) || !storedBindingId(pause.binding_id) || pause.binding_id !== value.binding_id) return false;
  if (pause.status === "unavailable") return fields(pause, ["status", "binding_id"]);
  if (pause.status !== "ready" || !revision(pause.revision) || typeof pause.paused !== "boolean"
    || !fields(pause, ["status", "binding_id", "revision", "paused", "pending"])) return false;
  return pause.pending == null || (record(pause.pending) && fields(pause.pending, ["command_id", "paused"])
    && identifier(pause.pending.command_id, 256) && typeof pause.pending.paused === "boolean");
}

export function isBindingPauseReceipt(value: unknown): value is IssueBindingPauseReceiptRecord {
  if (!record(value) || !fields(value, ["command_id", "binding_id", "revision", "paused", "outcome", "changed"])
    || !identifier(value.command_id, 256) || !identifier(value.binding_id, 512) || !revision(value.revision)
    || typeof value.paused !== "boolean" || typeof value.changed !== "boolean") return false;
  switch (value.outcome) {
    case "paused": return value.paused && value.changed;
    case "resumed": return !value.paused && value.changed;
    case "unchanged": return !value.changed;
    case "resume_superseded": return value.paused && !value.changed;
    default: return false;
  }
}

export function bindingPauseRequestNotice(
  value: unknown,
  command: Extract<KernelCommand, { type: "set_issue_binding_paused" }>,
): { notice: string; known: boolean } {
  const unknown = { notice: t("kernel.requestUnconfirmed"), known: false };
  if (!record(value) || !fields(value, ["command_id", "binding_id", "requested_paused", "accepted_revision", "receipt"])
    || value.command_id !== command.command_id || value.binding_id !== command.binding_id || value.requested_paused !== command.paused
    || !revision(value.accepted_revision) || value.accepted_revision < command.expected_revision) return unknown;
  if (value.receipt == null) return { notice: command.paused
    ? t("kernel.pauseAccepted")
    : t("kernel.resumeAccepted"), known: true };
  const receipt = value.receipt;
  if (!isBindingPauseReceipt(receipt) || receipt.command_id !== command.command_id || receipt.binding_id !== command.binding_id
    || receipt.revision !== value.accepted_revision || (receipt.outcome !== "resume_superseded" && receipt.paused !== command.paused)
    || (receipt.outcome === "resume_superseded" && command.paused)) return unknown;
  if (receipt.outcome === "unchanged") return { notice: t("kernel.alreadySet"), known: true };
  return { notice: receipt.outcome === "resume_superseded" ? t("kernel.stayedPaused")
    : receipt.paused ? t("kernel.pausedDone") : t("kernel.resumedDone"), known: true };
}

/** Collection/catalog revision and binding run revision are independent. */
export function preserveNewerBindingPause(incoming: IssueAutomationAnswer, previous: IssueAutomationAnswer | null): IssueAutomationAnswer {
  if (incoming.status !== "ready" || previous?.status !== "ready" || incoming.binding_id !== previous.binding_id) return incoming;
  const next = incoming.binding_pause;
  const prior = previous.binding_pause;
  if (next?.status === "ready" && prior?.status === "ready"
    && (next.revision < prior.revision || (next.revision === prior.revision && prior.pending == null && next.pending != null))) {
    return { ...incoming, binding_pause: prior };
  }
  return incoming;
}
