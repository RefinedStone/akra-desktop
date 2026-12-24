// 첫 부탁을 보내기 전에 필요한 것 넷의 지금 상태이다 (plan 57).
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
      ? { id: "gateway", title: "Akra Gateway", state: "blocked", detail: "연결하지 못했습니다. Akra 가 다시 시작하고 연결합니다." }
      : { id: "gateway", title: "Akra Gateway", state: "ok", detail: "연결됨" },
    blockedBy === "codex"
      ? { id: "codex", title: "Codex", state: "blocked", detail: "Codex 를 실행하지 못했습니다. 설치하면 저절로 다시 연결합니다.", command: INSTALL_CODEX }
      : ready ? { id: "codex", title: "Codex", state: "ok", detail: gateway.codexVersion ?? "실행 중" }
        : { id: "codex", title: "Codex", state: "wait", detail: "Gateway 에 연결되면 확인합니다." },
    !ready ? { id: "login", title: "Codex 로그인", state: "wait", detail: "Codex 가 준비되면 확인합니다." }
      : login.state === "in" ? { id: "login", title: "Codex 로그인", state: "ok", detail: login.method ?? "로그인됨" }
        : login.state === "unknown" ? { id: "login", title: "Codex 로그인", state: "wait", detail: "로그인 상태를 확인하지 못했습니다." }
          : { id: "login", title: "Codex 로그인", state: "todo", detail: login.error
            ?? (login.loginId ? "브라우저에서 로그인을 끝내세요. 창을 닫았으면 다시 여세요." : "로그인해야 답을 받을 수 있습니다. 브라우저가 열립니다.") },
    folder ? { id: "folder", title: "작업 폴더", state: "ok", detail: folderName(folder) }
      : { id: "folder", title: "작업 폴더", state: "todo", detail: "에이전트가 읽고 고칠 폴더입니다." },
  ];
}
