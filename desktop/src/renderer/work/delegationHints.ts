/** What the user can do about a backend reason. The Codex backend has its own login, separate from the Codex app. */
export function backendHint(reason: unknown): string | undefined {
  if (reason === "codex_auth_unavailable") return "Codex 위임 로그인이 필요합니다. 터미널에서 akra codex-delegation login 을 실행한 뒤 새로 고치세요.";
  return undefined;
}
