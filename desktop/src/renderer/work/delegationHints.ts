/** What the user can do about a backend reason. The Codex backend uses the Codex app's own login. */
export function backendHint(reason: unknown): string | undefined {
  if (reason === "codex_auth_unavailable") return "Codex에 ChatGPT 계정으로 로그인되어 있지 않습니다. Codex 앱에서 로그인한 뒤 새로 고치세요.";
  if (reason === "codex_config_incompatible") return "Codex 위임 도구 격리 설정을 확인해 주세요. 로그인 오류는 아닙니다.";
  if (reason === "chat_launcher_busy") return "Tunnel Launcher를 종료하면 Desktop이 작업 기록을 옮길 수 있습니다.";
  if (reason === "chat_home_migration_broken") return "작업 기록의 이전 상태를 확인할 수 없어 ChatGPT 작업을 일시 중지했습니다.";
  if (reason === "chat_home_migration_unavailable") return "작업 기록을 이전하지 못했습니다. Akra Desktop을 다시 시작해 주세요.";
  return undefined;
}

/** 위임이 멈춘 이유를 사용자가 읽을 문장으로 바꾼다. dot 이유는 plan 43 §5.4.1 의 보내기 전 재확인이 남긴다. */
export function delegationReasonHint(reason: unknown): string | undefined {
  if (reason === "dot_account_mismatch") return "dot 이 보낼 때 쓰는 계정이 위임을 낼 때 묶은 계정과 다릅니다. 보내지 않았습니다.";
  if (reason === "dot_backend_disabled") return "dot 위임이 꺼졌습니다. 보내지 않았습니다.";
  if (reason === "dot_binding_changed") return "dot, 메시지 방, 작업 폴더 중 하나가 위임을 낼 때와 다릅니다. 보내지 않았습니다.";
  if (reason === "dot_other_message") return "dot 이 일을 마쳤지만 그 사이 메시지 방에 다른 메시지가 있어 결과를 받지 않았습니다. dot 앱에서 확인하세요.";
  return undefined;
}
