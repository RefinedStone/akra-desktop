// Codex 로그인 상태이다 (plan 57). 공식 app-server 의 `account/read` 와 `account/login/*` 만 쓴다.
// Desktop 은 토큰을 받지도 저장하지도 않는다. 계정의 이메일도 상태에 두지 않는다.
import { create } from "zustand";

import { t } from "../../shared/i18n";
import type { Account } from "../../shared/protocol/generated/v2/Account";

export interface CodexLogin {
  /** `unknown` 은 아직 읽지 못했거나 읽기에 실패한 것이다. */
  state: "unknown" | "in" | "out";
  /** 로그인한 방법이다. 예: "ChatGPT 계정" */
  method: string | null;
  /** 브라우저로 열고 결과를 기다리는 로그인이다. 다시 누르면 app-server 가 앞 로그인을 취소하고 그 실패를 알린다. */
  loginId: string | null;
  error: string | null;
  /** 이 창이 로그인을 본 때이다 (ms). 그 앞에 실패한 턴은 이제 이어서 할 수 있다. */
  signedInAt: number;
}

export const useCodexLogin = create<CodexLogin>(() => ({ state: "unknown", method: null, loginId: null, error: null, signedInAt: 0 }));

const METHODS: Partial<Record<string, string>> = { chatgpt: t("session.chatgptAccount"), apiKey: t("session.apiKey") } satisfies Partial<Record<Account["type"], string>>;

/**
 * `account/read` 의 답을 반영한다. 모양이 맞지 않으면 "모름" 이다. 토큰이 취소되어도 로그인되어 있다고 답하므로, 진행 중인
 * 로그인과 그 실패는 지우지 않는다.
 */
export function applyAccountRead(response: unknown): void {
  const read = response as { account?: { type?: unknown } | null; requiresOpenaiAuth?: unknown } | null | undefined;
  if (typeof read?.requiresOpenaiAuth !== "boolean" || read.account === undefined) {
    useCodexLogin.setState({ state: "unknown", method: null });
  } else if (read.account === null && read.requiresOpenaiAuth) {
    useCodexLogin.setState({ state: "out", method: null, signedInAt: 0 });
  } else {
    useCodexLogin.setState((before) => ({ state: "in", method: METHODS[String(read.account?.type)] ?? t("session.noLoginNeeded"), ...(before.state === "out" && { loginId: null, error: null }) }));
  }
}

export const loginButton = ({ loginId, error }: CodexLogin): string => loginId ? t("session.reopenBrowser") : error ? t("common.retry") : t("common.signIn");

/** 인증이 거절된 턴에서 사람이 할 일이다. `button` 이 없으면 앱에서 로그인할 것이 없다. */
export function loginStep(login: CodexLogin, { startedAt, durationMs }: { /** Unix 초 */ startedAt: number | null; durationMs: number | null }): { text: string; button: string | null } {
  // 시작한 때는 초까지만 안다. 턴이 끝난 뒤의 로그인이 분명할 때만 이어서 하라고 한다.
  const ended = startedAt === null || durationMs === null ? Infinity : (startedAt + 1) * 1000 + durationMs;
  if (login.state === "in" && login.signedInAt > ended) return { text: t("session.signedInNow"), button: null };
  if (login.state === "unknown" || (login.state === "in" && login.method !== METHODS.chatgpt)) return { text: t("session.authRefused"), button: null };
  return { text: login.error ?? (login.loginId ? t("session.finishSignIn") : t("session.signedOut")), button: loginButton(login) };
}

/** 로그인에 관한 알림을 반영한다. 계정을 다시 읽어야 하는 알림이면 true 이다. */
export function applyLoginNotification(method: string, params: unknown): boolean {
  if (method === "account/login/completed") {
    const { loginId, success, error } = (params ?? {}) as { loginId?: unknown; success?: unknown; error?: unknown };
    if (success === true) useCodexLogin.setState({ signedInAt: Date.now() });
    if (loginId === useCodexLogin.getState().loginId) {
      useCodexLogin.setState({ loginId: null, error: success === true ? null : typeof error === "string" && error ? t("session.signInFailedBecause", { reason: error }) : t("session.signInFailed") });
    }
    return true;
  }
  return method === "account/updated";
}
