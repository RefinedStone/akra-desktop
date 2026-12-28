import { expect, it } from "vitest";
import type { DelegatedChatSettingsState } from "../../shared/delegatedChatSettings";
import type { TunnelObservation } from "../../shared/tunnelMonitor";
import { connectionVerdict, delegationVerdict } from "./tunnelVerdict";

const seen: TunnelObservation = { install: "ready", connection: "connected", chatLogin: "ready", delegation: "this_app", checkedAt: "" };
const on = { enabled: true, active: true, reason: null, revision: 1 } as DelegatedChatSettingsState;

it("says first whether ChatGPT reaches this PC, and names the next step where it can be done", () => {
  expect(connectionVerdict(seen)).toEqual({ warn: false, text: "연결되어 있습니다." });
  const stopped = { ...seen, connection: "offline", reason: "runtime_stopped" } as const;
  expect(connectionVerdict(stopped)).toEqual({ warn: true, text: "Tunnel 이 꺼져 있습니다.", next: "Tunnel Launcher 에서 시작하세요." });
  expect(connectionVerdict({ ...stopped, managedControl: true }).next).toBe("아래에서 시작하세요.");
  expect(connectionVerdict({ ...seen, install: "missing", managedInstall: "available" }).next).toBe("아래에서 설치하세요.");
  // 설치가 맞지 않으면 옛 연결을 연결이라고 하지 않는다.
  expect(connectionVerdict({ ...seen, install: "invalid" }).warn).toBe(true);
  expect(connectionVerdict({ ...seen, connection: "unknown", reason: undefined }).text).toBe("연결을 확인하지 못했습니다.");
});

it("says that work can be handed over only when the login, the account, and the holder agree", () => {
  expect(delegationVerdict(on, true, seen, "match")).toEqual({ warn: false, text: "일을 맡길 수 있습니다." });
  expect(delegationVerdict(on, true, seen, "unknown").text).toBe("로그인되어 있습니다.");
  for (const [change, account, text] of [
    [{ chatLogin: "login_required" }, null, "ChatGPT 에 로그인해야 합니다."], [{}, "login_required", "ChatGPT 에 로그인해야 합니다."],
    [{ chatLogin: "challenge" }, null, "ChatGPT 가 확인을 요청했습니다."], [{}, "mismatch", "ChatGPT 와 Codex 의 계정이 다릅니다."],
    [{ delegation: "other_app" }, "match", "다른 앱이 위임을 실행하고 있습니다."], [{ chatLogin: "unknown" }, null, "로그인을 아직 확인하지 못했습니다."],
  ] as const) expect(delegationVerdict(on, true, { ...seen, ...change }, account)).toMatchObject({ warn: true, text });
  expect(delegationVerdict(on, true, null, "match").text).not.toBe("일을 맡길 수 있습니다.");
  expect(delegationVerdict({ ...on, enabled: false, active: false, reason: "disabled" }, false, seen, null)).toEqual({ warn: false, text: "꺼짐 · 새 위임을 보내지 않습니다." });
  expect(delegationVerdict(null, false, seen, null)).toEqual({ warn: false, text: "꺼져 있습니다." });
});
