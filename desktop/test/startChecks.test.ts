// plan 57: 첫 부탁을 보내기 전에 필요한 것의 상태와, 그것을 언제 보이는지이다.
import { beforeEach, expect, it } from "vitest";

import { applyAccountRead, applyLoginNotification, loginStep, useCodexLogin, type CodexLogin } from "../src/renderer/session/codexLogin";
import { useDesktopStore, type GatewayInfo, type WorkspaceFolder } from "../src/renderer/session/desktopStore";
import { startChecks } from "../src/renderer/session/startChecks";
import type { ConnectionState } from "../src/shared/bridge";
import { isCodexLoginUrl } from "../src/shared/providerLinks";

const connection: ConnectionState = { phase: "connected", endpoint: "fake" };
const gateway: GatewayInfo = { gatewayVersion: "2.0.0", codexVersion: "codex-cli 1.0.0", startedAt: "", upstreamRestarts: 0 };
const login = (state: CodexLogin["state"], more: Partial<CodexLogin> = {}): CodexLogin => ({ state, method: null, loginId: null, error: null, signedInAt: 0, ...more });
const folders = [{ cwd: "/work/shop", threads: [] }] as unknown as WorkspaceFolder[];
const ready = { connection, blockedBy: null, gateway, folders: [] };
const states = (checks: ReturnType<typeof startChecks>) => checks?.map((check) => check.state);

beforeEach(() => useCodexLogin.setState(login("unknown")));

it("shows the list only when something blocks or a new person has no folder", () => {
  expect(states(startChecks(ready, login("in"), null))).toEqual(["ok", "ok", "ok", "todo"]);
  expect(startChecks(ready, login("in"), "/work/shop")).toBeNull();
  expect(startChecks({ ...ready, folders }, login("in"), null)).toBeNull();
  expect(startChecks({ ...ready, folders }, login("unknown"), null)).toBeNull();
  expect(states(startChecks({ ...ready, folders }, login("out"), "/work/shop"))).toEqual(["ok", "ok", "todo", "ok"]);
  // 처음 붙는 동안에는 스레드가 없는지 아직 모른다.
  expect(startChecks({ ...ready, connection: { ...connection, phase: "connecting" }, gateway: null }, login("unknown"), null)).toBeNull();
});

it("names what blocks and does not guess what comes after it", () => {
  expect(states(startChecks({ ...ready, blockedBy: "gateway" }, login("in"), "/w"))).toEqual(["blocked", "wait", "wait", "ok"]);
  const codex = startChecks({ ...ready, blockedBy: "codex" }, login("out"), null)!;
  expect(states(codex)).toEqual(["ok", "blocked", "wait", "todo"]);
  expect(codex[1]!.command).toBe("npm install -g @openai/codex");
});

it("keeps the reason while it reconnects and drops it when Codex answers", () => {
  const { setConnection, clearBlock } = useDesktopStore.getState();
  setConnection({ phase: "disconnected", endpoint: "fake", cause: "codex" });
  setConnection({ phase: "connecting", endpoint: "fake" });
  setConnection(connection);
  expect(useDesktopStore.getState().blockedBy).toBe("codex");
  clearBlock();
  expect(useDesktopStore.getState().blockedBy).toBeNull();
  setConnection({ phase: "disconnected", endpoint: "fake" });
  expect(useDesktopStore.getState().blockedBy).toBeNull();
});

it("reads the login without keeping the account address", () => {
  applyAccountRead({ account: null, userId: null, requiresOpenaiAuth: true });
  expect(useCodexLogin.getState().state).toBe("out");
  applyAccountRead({ account: { type: "chatgpt", email: "person@example.com", planType: "plus" }, requiresOpenaiAuth: true });
  expect(useCodexLogin.getState()).toEqual(login("in", { method: "ChatGPT 계정" }));
  applyAccountRead({ account: null, requiresOpenaiAuth: false });
  expect(useCodexLogin.getState().state).toBe("in");
  applyAccountRead(undefined);
  expect(useCodexLogin.getState().state).toBe("unknown");
});

it("ignores the cancelled first login when a second one is open", () => {
  useCodexLogin.setState(login("out", { loginId: "second" }));
  expect(applyLoginNotification("account/login/completed", { loginId: "first", success: false, error: "Login cancelled" })).toBe(true);
  expect(useCodexLogin.getState()).toEqual(login("out", { loginId: "second" }));
  applyLoginNotification("account/login/completed", { loginId: "second", success: false, error: "denied" });
  expect(useCodexLogin.getState()).toEqual(login("out", { error: "로그인하지 못했습니다: denied" }));
  expect(applyLoginNotification("account/rateLimits/updated", {})).toBe(false);
});

it("offers the login only when it can help the refused turn", () => {
  const chatgpt = { method: "ChatGPT 계정" };
  expect(loginStep(login("out"), 100).button).toBe("로그인");
  // 토큰이 취소되어도 app-server 는 로그인되어 있다고 답한다.
  expect(loginStep(login("in", chatgpt), 100).button).toBe("로그인");
  expect(loginStep(login("in", { ...chatgpt, loginId: "a" }), 100).button).toBe("브라우저 다시 열기");
  expect(loginStep(login("in", { method: "API 키" }), 100)).toEqual({ text: expect.stringContaining("API 키"), button: null });
  applyLoginNotification("account/login/completed", { loginId: "other", success: true, error: null });
  expect(loginStep(useCodexLogin.getState(), 100)).toEqual({ text: expect.stringContaining("이어서 하세요"), button: null });
  expect(loginStep(useCodexLogin.getState(), Date.now() / 1000 + 60).button).toBe("로그인");
});

it("opens only the official login page", () => {
  expect(isCodexLoginUrl("https://auth.openai.com/oauth/authorize?client_id=x")).toBe(true);
  for (const url of ["http://auth.openai.com/", "https://auth.openai.com.evil.example/", "https://auth.openai.com@evil.example/",
    "https://user@auth.openai.com/", "https://auth.openai.com:8443/", "javascript:alert(1)", "", null]) expect(isCodexLoginUrl(url)).toBe(false);
});
