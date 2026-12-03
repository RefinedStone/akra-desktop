/** What the user can do about a backend reason. The Codex backend uses the Codex app's own login. */
export function backendHint(reason: unknown): string | undefined {
  if (reason === "codex_auth_unavailable") return "Codex에 ChatGPT 계정으로 로그인되어 있지 않습니다. Codex 앱에서 로그인한 뒤 새로 고치세요.";
  return undefined;
}
