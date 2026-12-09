/** What the user can do about a backend reason. The Codex backend uses the Codex app's own login. */
export function backendHint(reason: unknown): string | undefined {
  if (reason === "codex_auth_unavailable") return "Codex에 ChatGPT 계정으로 로그인되어 있지 않습니다. Codex 앱에서 로그인한 뒤 새로 고치세요.";
  if (reason === "codex_config_incompatible") return "Codex 위임 도구 격리 설정을 확인해 주세요. 로그인 오류는 아닙니다.";
  if (reason === "chat_launcher_busy") return "Tunnel Launcher를 종료하면 Desktop이 작업 기록을 옮길 수 있습니다.";
  if (reason === "chat_home_migration_broken") return "작업 기록의 이전 상태를 확인할 수 없어 ChatGPT 작업을 일시 중지했습니다.";
  if (reason === "chat_home_migration_unavailable") return "작업 기록을 이전하지 못했습니다. Akra Desktop을 다시 시작해 주세요.";
  return undefined;
}
