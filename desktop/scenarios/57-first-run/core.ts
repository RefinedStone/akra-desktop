// plan 57 의 단계마다 앱이 받는 값이다. 값은 모두 지어낸 값이다.
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";

export function answer(method: string, _params: unknown, stage: string): GatewayAnswer | undefined {
  if (method === "account/read" && stage === "login") return { result: { account: null, userId: null, requiresOpenaiAuth: true } };
  if (method === "account/login/start") return { result: { type: "chatgpt", loginId: "login-1", authUrl: "https://auth.openai.com/oauth/authorize" } };
  return undefined;
}
