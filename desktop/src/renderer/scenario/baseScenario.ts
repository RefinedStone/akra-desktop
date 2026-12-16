// 모든 화면 시나리오(plan 44)의 바탕이다: 첫 접속과 앱 시작이 부르는 것의 답이다. 값은 모두 지어낸 값이다.
import { GENERATED_CODEX_VERSION } from "../../shared/protocol/version";
import type { RateLimitSnapshot } from "../../shared/protocol/generated/v2/RateLimitSnapshot";
import { DEFAULT_SETTINGS } from "../../shared/settings";
import type { GatewayAnswer, ScenarioBase } from "./scenarioBridge";

const ANSWERS: Record<string, unknown> = {
  initialize: { codexHome: "/home/example/.codex", platformFamily: "unix", platformOs: "linux", userAgent: "codex_cli_rs/0.0.0" },
  "akra/gateway/info": { codexVersion: GENERATED_CODEX_VERSION, gatewayVersion: "0.0.0-scenario", startedAt: "2026-01-01T00:00:00Z", upstreamRestarts: 0 },
  "akra/mcp/writeApproval/subscribe": {},
  "akra/kernel/extensions/attach": { kernel: "scenario-extensions", generation: 0 },
  "akra/kernel/extensions/list": [],
  "thread/list": { data: [], nextCursor: null, backwardsCursor: null },
  "thread/loaded/list": { data: [] },
  "account/rateLimits/read": {
    rateLimits: {
      limitId: "codex", limitName: null, normalModelSlug: null,
      primary: { usedPercent: 12, windowDurationMins: 300, resetsAt: 1767232800 },
      secondary: { usedPercent: 30, windowDurationMins: 10080, resetsAt: 1767744000 },
      credits: null, individualLimit: null, spendControlReached: null, planType: null, rateLimitReachedType: null,
    } satisfies RateLimitSnapshot,
  },
};

export const BASE_SCENARIO: ScenarioBase = {
  answer(method: string): GatewayAnswer | undefined {
    return method in ANSWERS ? { result: ANSWERS[method] } : undefined;
  },
  bridge: {
    "settings.get": DEFAULT_SETTINGS,
    "zoom.get": {},
    isAppFocused: true,
    "dots.getEnabled": false,
    "delegatedChat.state": { enabled: false, active: false, reason: "disabled", revision: 0 },
    "delegatedChat.enabled": false,
    "browser.agent.setActiveThread": undefined,
  },
};
