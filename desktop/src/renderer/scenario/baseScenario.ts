// 모든 화면 시나리오(plan 44)의 바탕이다: 첫 접속과 앱 시작이 부르는 것의 답이다. 값은 모두 지어낸 값이다.
import { KERNEL_PROTOCOL_VERSION, type AttachResponse, type KernelQueryAnswer } from "../../shared/kernel-protocol/generated";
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
  // 작업 폴더를 고르면 그 저장소의 kernel 에 붙는다.
  "akra/kernel/attach": { client_id: "scenario-client", kernel: "scenario-kernel", protocol_version: KERNEL_PROTOCOL_VERSION } satisfies AttachResponse,
  "thread/list": { data: [], nextCursor: null, backwardsCursor: null },
  "thread/loaded/list": { data: [] },
  "account/read": { account: { type: "chatgpt", email: null, planType: "plus", workspaceName: null }, userId: null, requiresOpenaiAuth: true },
  "account/rateLimits/read": {
    rateLimits: {
      limitId: "codex", limitName: null, normalModelSlug: null,
      primary: { usedPercent: 12, windowDurationMins: 300, resetsAt: 1767232800 },
      secondary: { usedPercent: 30, windowDurationMins: 10080, resetsAt: 1767744000 },
      credits: null, individualLimit: null, spendControlReached: null, planType: null, rateLimitReachedType: null,
    } satisfies RateLimitSnapshot,
  },
};

/** kernel 에 붙은 모든 화면이 읽는 query 의 답이다. */
const KERNEL_QUERIES: Partial<Record<string, KernelQueryAnswer>> = {
  attention: { type: "attention", items: [] },
};

export const BASE_SCENARIO: ScenarioBase = {
  answer(method: string, params: unknown): GatewayAnswer | undefined {
    // Ordinary scenarios simulate a Gateway without the optional Akra work host.
    if (method === "akra/work/read") return { error: { code: -32601, message: "Work host unavailable" } };
    if (method === "akra/kernel/query") {
      const answer = KERNEL_QUERIES[String((params as { query?: { type?: unknown } } | null)?.query?.type)];
      return answer ? { result: answer } : undefined;
    }
    return method in ANSWERS ? { result: ANSWERS[method] } : undefined;
  },
  bridge: {
    "settings.get": DEFAULT_SETTINGS,
    "settings.editors": [{ id: "vscode", name: "VS Code" }],
    "zoom.get": {},
    isAppFocused: true,
    realFolders: (folders) => [...folders],
    folderExists: true,
    freeSpace: null,
    "dots.getEnabled": false,
    "searchModel.get": { state: "absent", received: 0, total: 135_429_554, needed: 335_429_554, failure: null },
    "delegatedChat.state": { enabled: false, active: false, reason: "disabled", revision: 0 },
    "delegatedChat.enabled": false,
    "browser.agent.setActiveThread": undefined,
  },
};
