import type { DelegatedChatSettingsState } from "../../shared/delegatedChatSettings";
import type { TunnelObservation } from "../../shared/tunnelMonitor";
import { delegatedChatSettingsText } from "../views/useDelegatedChatSettings";
import type { AccountStatus } from "./delegationHints";

/** 패널이 먼저 말하는 결론이다. `warn` 은 사람이 바라는 것과 다르다는 뜻이고, `next` 는 사람이 할 일이다. */
export interface Verdict { warn: boolean; text: string; next?: string }

const LAUNCHER = "Tunnel Launcher 에서";

/** ChatGPT 가 이 PC 의 도구를 쓸 길이 이어져 있는지이다. */
export function connectionVerdict({ install, managedInstall, managedControl, connection, reason }: TunnelObservation): Verdict {
  if (install !== "ready") return {
    warn: true, text: install === "missing" ? "Tunnel 이 설치되지 않았습니다." : "설치한 Tunnel 의 파일이 맞지 않습니다.",
    next: managedInstall === "available" ? "아래에서 설치하세요." : `${LAUNCHER} ${install === "missing" ? "" : "다시 "}설치하세요.`,
  };
  if (connection === "connected") return { warn: false, text: "연결되어 있습니다." };
  const where = managedControl ? "아래에서" : LAUNCHER;
  switch (reason) {
    case "config_missing": return { warn: true, text: "Tunnel 의 설정이 없습니다.", next: `${where} 설정하세요.` };
    case "config_invalid": return { warn: true, text: "Tunnel 의 설정 파일이 맞지 않습니다.", next: `${where} 다시 설정하세요.` };
    case "runtime_stopped": return { warn: true, text: "Tunnel 이 꺼져 있습니다.", next: `${where} 시작하세요.` };
    case "runtime_unready": return { warn: true, text: "Tunnel 이 아직 준비되지 않았습니다.", next: "잠시 뒤에 새로 고치세요." };
    case "stale": return { warn: true, text: "Tunnel 은 켜져 있지만 서버와 연락이 끊겼습니다.", next: `네트워크를 확인하세요. 계속되면 ${where} 다시 시작하세요.` };
    default: return { warn: true, text: "연결을 확인하지 못했습니다.", next: `${LAUNCHER} 상태를 확인하고 새로 고치세요.` };
  }
}

/** Akra 가 ChatGPT 에 일을 맡길 수 있는지이다. `account` 는 작업 폴더를 열어야 알고, 모르면 null 이다. */
export function delegationVerdict(settings: DelegatedChatSettingsState | null | undefined, enabled: boolean, seen: TunnelObservation | null, account: AccountStatus | null): Verdict {
  if (settings && !settings.active) return { warn: settings.reason !== "disabled", text: delegatedChatSettingsText(settings) };
  if (!enabled) return { warn: false, text: "꺼져 있습니다." };
  if (!seen) return { warn: false, text: "켜져 있습니다. 로그인은 아직 확인하지 못했습니다." };
  if (seen.delegation === "other_app") return { warn: true, text: "다른 앱이 위임을 실행하고 있습니다.", next: "Tunnel Launcher 를 쓰고 있으면 닫으세요." };
  if (seen.chatLogin === "challenge") return { warn: true, text: "ChatGPT 가 확인을 요청했습니다.", next: "위임에서 로그인 창을 열어 마치세요." };
  if (seen.chatLogin === "login_required" || account === "login_required") return { warn: true, text: "ChatGPT 에 로그인해야 합니다.", next: "위임에서 로그인 창을 여세요." };
  if (account === "mismatch") return { warn: true, text: "ChatGPT 와 Codex 의 계정이 다릅니다.", next: "위임에서 로그인 창을 열어 같은 계정으로 들어가세요." };
  if (seen.chatLogin !== "ready" || seen.delegation !== "this_app") return { warn: true, text: "로그인을 아직 확인하지 못했습니다.", next: "위임을 열면 확인합니다." };
  return account === "match" ? { warn: false, text: "일을 맡길 수 있습니다." }
    : { warn: false, text: "로그인되어 있습니다.", next: "Codex 와 같은 계정인지는 작업 폴더의 대화를 열면 확인합니다." };
}
