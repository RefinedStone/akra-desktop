import { t } from "../../shared/i18n";
import { codexTooOldNote } from "../session/codexVersion";

/** 뒤에 지금 판이 붙는다. */
const CODEX_TOO_OLD = "codex_too_old:";

const WORDS: Readonly<Record<string, string>> = {
  ready: t("common.ready"), unavailable: t("work.unavailable"), quota: t("work.quota"), open: t("work.circuitOpen"),
  login_required: t("work.signInNeeded"), challenge: t("work.chatgptCheck"), match: t("work.accountSame"), mismatch: t("work.accountDifferent"),
  chat_account_mismatch: t("work.accountDifferent"), unknown: t("common.unknown"),
  // 보낸 단계
  not_sent: t("work.notSent"), sending: t("work.sending"), accepted: t("work.accepted"), observed: t("work.delivered"), uncertain: t("work.deliveryUncertain"),
  // 일의 단계
  working: t("work.working"), complete: t("common.done"), stopped: t("common.stopped"), failed: t("common.failed"), disconnected: t("common.connectionLost"), blocked: t("common.blocked"), unreachable: t("work.unreachable"),
  // 끝난 이유와 복구
  transient: t("work.transient"), interrupted: t("common.stopped"), needs_human: t("work.needsHuman"), rejected: t("work.rejected"), result_invalid: t("work.resultUnreadable"),
  in_progress: t("common.running"), exhausted: t("work.exhausted"),
  rate_limited: t("work.rateLimited"), usage_limit_exceeded: t("work.quota"), deadline_exceeded: t("work.deadlineExceeded"), policy_blocked: t("work.policyBlocked"),
  budget_exhausted: t("conversation.dotBusy"),
  outcome_unknown: t("work.outcomeUnknown"), chat_manual_action: t("work.manualAction"), chat_approval: t("work.chatApproval"),
  chat_account_unknown: t("work.accountUnknown"), chat_model_unconfirmed: t("work.modelUnconfirmed"),
  chat_job_missing: t("work.jobMissing"), chat_recovery_exhausted: t("work.recoveryExhausted"),
  chat_queue_full: t("work.queueFull"), chat_host_busy: t("work.hostBusy"),
  desktop_unavailable: t("work.desktopUnavailable"), codex_unavailable: t("work.codexUnavailable"),
  codex_restart: t("work.codexRestart"), codex_interrupted: t("work.codexInterrupted"),
  // 확인한 곳
  browser: t("work.sourceBrowser"), stream: t("work.sourceStream"), callback: t("work.sourceCallback"), coordinator: "Akra",
};

/** 위임 백엔드가 준 값을 사용자가 읽을 말로 바꾼다. 모르는 값은 그대로 보인다. */
/** ChatGPT 의 계정이 Codex 의 계정과 같은지이다. 화면의 글은 `delegationWord` 가 준다. */
export type AccountStatus = "login_required" | "mismatch" | "match" | "unknown";

export const delegationWord = (value: string): string => value.startsWith(CODEX_TOO_OLD) ? t("work.codexUnavailable") : WORDS[value] ?? value;

/** What the user can do about a backend reason. The Codex backend uses the Codex app's own login. */
export function backendHint(reason: unknown): string | undefined {
  if (reason === "codex_auth_unavailable") return t("work.codexLoginHint");
  if (typeof reason === "string" && reason.startsWith(CODEX_TOO_OLD)) return codexTooOldNote(reason.slice(CODEX_TOO_OLD.length));
  if (reason === "codex_config_incompatible") return t("work.isolationHint");
  if (reason === "chat_launcher_busy") return t("work.launcherHint");
  if (reason === "chat_home_migration_broken") return t("work.recordsUnknownHint");
  if (reason === "chat_home_migration_unavailable") return t("work.recordsNotMovedHint");
  return undefined;
}

/** 위임이 멈춘 이유를 사용자가 읽을 문장으로 바꾼다. dot 이유는 plan 43 §5.4.1 의 보내기 전 재확인이 남긴다. */
export function delegationReasonHint(reason: unknown): string | undefined {
  if (reason === "dot_account_mismatch") return t("work.dotAccountHint");
  if (reason === "dot_backend_disabled") return t("work.dotOffHint");
  if (reason === "dot_binding_changed") return t("work.dotChangedHint");
  if (reason === "dot_other_message") return t("work.dotOtherMessageHint");
  return undefined;
}
