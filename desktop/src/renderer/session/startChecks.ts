// 첫 부탁을 보내기 전에 필요한 것 넷의 지금 상태이다 (plan 57).
import { t } from "../../shared/i18n";
import { folderName } from "../sidebar/threadStatus";
import type { CodexLogin } from "./codexLogin";
import type { DesktopState } from "./desktopStore";

const INSTALL_CODEX = "npm install -g @openai/codex";

export interface StartCheck {
  id: "gateway" | "codex" | "login" | "folder";
  title: string;
  state: "ok" | "todo" | "blocked" | "wait";
  detail: string;
  /** 터미널에서 실행할 명령이다. */
  command?: string;
}

/** 넷의 상태이다. 보일 까닭이 없으면 null 이다: 스레드가 있는 사람에게 폴더를 고르라고 하지 않는다. */
export function startChecks(
  { connection, blockedBy, gateway, folders }: Pick<DesktopState, "connection" | "blockedBy" | "gateway" | "folders">,
  login: CodexLogin, folder: string | null,
): StartCheck[] | null {
  // 세션을 읽은 뒤에만 스레드가 없다고 말할 수 있다.
  const ready = !blockedBy && connection?.phase === "connected" && gateway !== null;
  if (!blockedBy && !(ready && (login.state === "out" || (!folder && folders.length === 0)))) return null;
  return [
    blockedBy === "gateway"
      ? { id: "gateway", title: "Akra Gateway", state: "blocked", detail: t("session.gatewayStarting") }
      : { id: "gateway", title: "Akra Gateway", state: "ok", detail: t("common.connected") },
    blockedBy === "codex"
      ? { id: "codex", title: "Codex", state: "blocked", detail: t("session.codexMissing"), command: INSTALL_CODEX }
      : ready ? { id: "codex", title: "Codex", state: "ok", detail: gateway.codexVersion ?? t("common.runningNow") }
        : { id: "codex", title: "Codex", state: "wait", detail: t("session.checkedAfterGateway") },
    !ready ? { id: "login", title: t("session.codexSignIn"), state: "wait", detail: t("session.checkedAfterCodex") }
      : login.state === "in" ? { id: "login", title: t("session.codexSignIn"), state: "ok", detail: login.method ?? t("common.signedIn") }
        : login.state === "unknown" ? { id: "login", title: t("session.codexSignIn"), state: "wait", detail: t("session.signInUnknown") }
          : { id: "login", title: t("session.codexSignIn"), state: "todo", detail: login.error
            ?? (login.loginId ? t("session.finishSignIn") : t("session.signInToAnswer")) },
    folder ? { id: "folder", title: t("common.workingFolder"), state: "ok", detail: folderName(folder) }
      : { id: "folder", title: t("common.workingFolder"), state: "todo", detail: t("session.folderHint") },
  ];
}
