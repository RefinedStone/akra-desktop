// Codex 로그인 상태이다 (plan 57). 공식 app-server 의 `account/read` 와 `account/login/*` 만 쓴다.
// Desktop 은 토큰을 받지도 저장하지도 않는다. 계정의 이메일도 상태에 두지 않는다.
import { create } from "zustand";

import type { Account } from "../../shared/protocol/generated/v2/Account";

export interface CodexLogin {
  /** `unknown` 은 아직 읽지 못했거나 읽기에 실패한 것이다. */
  state: "unknown" | "in" | "out";
  /** 로그인한 방법이다. 예: "ChatGPT 계정" */
  method: string | null;
  /** 브라우저로 열고 결과를 기다리는 로그인이다. 다시 누르면 app-server 가 앞 로그인을 취소하고 그 실패를 알린다. */
  loginId: string | null;
  error: string | null;
}

const UNKNOWN: CodexLogin = { state: "unknown", method: null, loginId: null, error: null };
export const useCodexLogin = create<CodexLogin>(() => UNKNOWN);

const METHODS: Partial<Record<string, string>> = { chatgpt: "ChatGPT 계정", apiKey: "API 키" } satisfies Partial<Record<Account["type"], string>>;

/** `account/read` 의 답을 반영한다. 모양이 맞지 않으면 "모름" 이다. */
export function applyAccountRead(response: unknown): void {
  const read = response as { account?: { type?: unknown } | null; requiresOpenaiAuth?: unknown } | null | undefined;
  if (typeof read?.requiresOpenaiAuth !== "boolean" || read.account === undefined) {
    useCodexLogin.setState(UNKNOWN);
  } else if (read.account === null && read.requiresOpenaiAuth) {
    useCodexLogin.setState({ state: "out", method: null });
  } else {
    useCodexLogin.setState({ ...UNKNOWN, state: "in", method: METHODS[String(read.account?.type)] ?? "로그인이 필요 없는 설정" });
  }
}

/** 로그인에 관한 알림을 반영한다. 계정을 다시 읽어야 하는 알림이면 true 이다. */
export function applyLoginNotification(method: string, params: unknown): boolean {
  if (method === "account/login/completed") {
    const { loginId, success, error } = (params ?? {}) as { loginId?: unknown; success?: unknown; error?: unknown };
    if (loginId === useCodexLogin.getState().loginId) {
      useCodexLogin.setState({ loginId: null, error: success === true ? null : `로그인하지 못했습니다${typeof error === "string" && error ? `: ${error}` : "."}` });
    }
    return true;
  }
  return method === "account/updated";
}
