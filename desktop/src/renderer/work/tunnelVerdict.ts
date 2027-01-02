import type { DelegatedChatSettingsState } from "../../shared/delegatedChatSettings";
import { t } from "../../shared/i18n";
import type { TunnelObservation } from "../../shared/tunnelMonitor";
import { delegatedChatSettingsText } from "../views/useDelegatedChatSettings";
import type { AccountStatus } from "./delegationHints";

/** 패널이 먼저 말하는 결론이다. `warn` 은 사람이 바라는 것과 다르다는 뜻이고, `next` 는 사람이 할 일이다. */
export interface Verdict { warn: boolean; text: string; next?: string }

const LAUNCHER = t("work.inLauncher");

/** ChatGPT 가 이 PC 의 도구를 쓸 길이 이어져 있는지이다. */
export function connectionVerdict({ install, managedInstall, managedControl, connection, reason }: TunnelObservation): Verdict {
  if (install !== "ready") return {
    warn: true, text: install === "missing" ? t("work.tunnelNotInstalled") : t("work.tunnelFilesWrong"),
    next: managedInstall === "available" ? t("work.installBelow") : install === "missing" ? t("work.install", { where: LAUNCHER }) : t("work.installAgain", { where: LAUNCHER }),
  };
  if (connection === "connected") return { warn: false, text: t("work.connectedNow") };
  const where = managedControl ? t("work.below") : LAUNCHER;
  switch (reason) {
    case "config_missing": return { warn: true, text: t("work.tunnelNoConfig"), next: t("work.configure", { where }) };
    case "config_invalid": return { warn: true, text: t("work.tunnelConfigWrong"), next: t("work.configureAgain", { where }) };
    case "runtime_stopped": return { warn: true, text: t("work.tunnelOff"), next: t("work.start", { where }) };
    case "runtime_unready": return { warn: true, text: t("work.tunnelNotReady"), next: t("work.refreshSoon") };
    case "stale": return { warn: true, text: t("work.tunnelLost"), next: t("work.checkNetwork", { where }) };
    default: return { warn: true, text: t("work.connectionUnknown"), next: t("work.checkRefresh", { where: LAUNCHER }) };
  }
}

/** Akra 가 ChatGPT 에 일을 맡길 수 있는지이다. `account` 는 작업 폴더를 열어야 알고, 모르면 null 이다. */
export function delegationVerdict(settings: DelegatedChatSettingsState | null | undefined, enabled: boolean, seen: TunnelObservation | null, account: AccountStatus | null): Verdict {
  if (settings && !settings.active) return { warn: settings.reason !== "disabled", text: delegatedChatSettingsText(settings) };
  if (!enabled) return { warn: false, text: t("work.isOff") };
  if (!seen) return { warn: false, text: t("work.isOnLoginUnknown") };
  if (seen.delegation === "other_app") return { warn: true, text: t("work.otherAppDelegates"), next: t("work.closeLauncher") };
  if (seen.chatLogin === "challenge") return { warn: true, text: t("work.chatgptAsks"), next: t("work.finishLogin") };
  if (seen.chatLogin === "login_required" || account === "login_required") return { warn: true, text: t("work.mustSignIn"), next: t("work.openLoginWindow") };
  if (account === "mismatch") return { warn: true, text: t("work.accountsDiffer"), next: t("work.useSameAccount") };
  if (seen.chatLogin !== "ready" || seen.delegation !== "this_app") return { warn: true, text: t("work.loginNotChecked"), next: t("work.checksWhenOpened") };
  return account === "match" ? { warn: false, text: t("work.canDelegate") }
    : { warn: false, text: t("work.isSignedIn"), next: t("work.accountCheckedLater") };
}
