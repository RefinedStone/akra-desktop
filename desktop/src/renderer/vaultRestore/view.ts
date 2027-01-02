// 복원 창의 글이다. preload 도 읽는 `shared/vaultRestore.ts` 에 두지 않는다: preload 에 번역표가 들어가지 않는다.
import { t } from "../../shared/i18n";
import { isReconnectableHold, type VaultRelockCause, type VaultRestoreHold, type VaultRestoreViewState } from "../../shared/vaultRestore";

const HOLD_TEXT: Record<VaultRestoreHold, string> = {
  profile_automation: t("vaultRestore.holdAutomation"),
  profile_dev_renderer: t("vaultRestore.holdDevServer"),
  profile_hidden_window: t("vaultRestore.holdHidden"),
  window_not_visible: t("vaultRestore.holdNotVisible"),
  agent_working: t("vaultRestore.holdAgent"),
  os_locked: t("vaultRestore.holdLocked"),
  os_lock_unavailable: t("vaultRestore.holdLockUnknown"),
  os_lock_unsupported: t("vaultRestore.holdLockUnsupported"),
  system_suspended: t("vaultRestore.holdSuspended"),
  source_unavailable: t("vaultRestore.holdSource"),
  platform_unsupported: t("vaultRestore.holdPlatform"),
  confirmation_cancelled: t("vaultRestore.holdCancelled"),
  locked: t("vaultRestore.holdVaultLocked"),
  latest_read_failed: t("vaultRestore.holdLatest"),
  not_bound: t("vaultRestore.holdNotBound"),
  published_copy_changed: t("vaultRestore.holdChanged"),
  marker_moved: t("vaultRestore.holdMoved"),
  marker_duplicated: t("vaultRestore.holdDuplicated"),
  marker_missing: t("vaultRestore.holdMissing"),
  changed_during_review: t("vaultRestore.holdDuringReview"),
  mapping_rejected: t("vaultRestore.holdRejected"),
  record_unavailable: t("vaultRestore.holdRecord"),
  write_outcome_unknown: t("vaultRestore.holdOutcome"),
};

const RELOCK_TEXT: Record<VaultRelockCause, string> = {
  user: t("vaultRestore.relockUser"),
  window_closed: t("vaultRestore.relockClosed"),
  window_hidden: t("vaultRestore.relockHidden"),
  renderer_changed: t("vaultRestore.relockRenderer"),
  session_expired: t("vaultRestore.relockExpired"),
  os_lock: t("vaultRestore.relockScreen"),
  suspend: t("vaultRestore.relockSuspend"),
  project_switch: t("vaultRestore.relockProject"),
  agent_working: t("vaultRestore.relockAgent"),
};

export type VaultRestoreAction = "unlock" | "lock" | "review";

/** 화면이 그리는 값이다. 상태마다 제목, 설명, 누를 수 있는 동작을 정한다. */
export interface VaultRestoreView {
  heading: string;
  detail: string;
  actions: VaultRestoreAction[];
}

export function vaultRestoreView(state: VaultRestoreViewState): VaultRestoreView {
  switch (state.phase) {
    case "locked":
      return {
        heading: t("vaultRestore.locked"),
        detail: state.cause ? t("vaultRestore.confirmAgain", { cause: RELOCK_TEXT[state.cause] }) : t("vaultRestore.confirmFirst"),
        actions: ["unlock"],
      };
    case "opening":
      return { heading: t("vaultRestore.opening"), detail: t("vaultRestore.openingNote"), actions: ["lock"] };
    case "reviewing":
      return { heading: t("vaultRestore.preparing"), detail: t("vaultRestore.preparingNote"), actions: ["lock"] };
    case "reconnecting":
      return { heading: t("vaultRestore.reconnecting"), detail: t("vaultRestore.reconnectingNote"), actions: ["lock"] };
    case "held":
      return {
        heading: t("vaultRestore.held"),
        detail: HOLD_TEXT[state.reason] + (isReconnectableHold(state.reason) && state.canReconnect !== true ? ` ${t("vaultRestore.cannotReconnect")}` : ""),
        actions: isReconnectableHold(state.reason) && state.canReconnect === true ? ["review", "lock"] : ["unlock"],
      };
    case "restored":
      return { heading: t("vaultRestore.restored"), detail: t("vaultRestore.restoredNote"), actions: ["lock"] };
    case "review":
      return { heading: t("vaultRestore.review"), detail: t("vaultRestore.reviewNote"), actions: ["lock"] };
  }
}
