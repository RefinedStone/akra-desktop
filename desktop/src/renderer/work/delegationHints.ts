/** What the user can do about a backend reason. The Codex backend uses the Codex app's own login. */
export function backendHint(reason: unknown): string | undefined {
  if (reason === "codex_auth_unavailable") return "Codex에 ChatGPT 계정으로 로그인되어 있지 않습니다. Codex 앱에서 로그인한 뒤 새로 고치세요.";
  if (reason === "codex_config_incompatible") return "Codex 위임 도구 격리 설정을 확인해 주세요. 로그인 오류는 아닙니다.";
  if (reason === "chat_launcher_busy") return "Tunnel Launcher? ???? Desktop? ?? ??? ?? ? ????.";
  if (reason === "chat_home_migration_broken") return "?? ??? ?? ??? ??? ? ?? ChatGPT ??? ?? ??????.";
  if (reason === "chat_home_migration_unavailable") return "?? ??? ???? ?????. Akra Desktop? ?? ??? ???.";
  return undefined;
}
