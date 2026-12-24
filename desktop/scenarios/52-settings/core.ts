// plan 52 의 값 층이다 (plan 44 §5.2): 설정 창이 가장 긴 때이다. 원격 호스트 둘과 확장 둘이 있다. 새 core 칸은 없다.
import type { ExtensionManifest } from "../../src/renderer/extensions/extensionState";
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";
import { GENERATED_CODEX_VERSION } from "../../src/shared/protocol/version";

export const WORKSPACE = "/work/shop-web";
const extension = (id: string, version: number, scope: ExtensionManifest["scope"], enabled: boolean): ExtensionManifest =>
  ({ id, version, scope, enabled, desired_enabled: enabled, compatible: true, lifecycle: enabled ? "enabled" : "disabled", revision: 1, generation: 0 });

export function answer(method: string, params: unknown): GatewayAnswer | undefined {
  if (method === "akra/gateway/info") {
    return { result: { codexVersion: GENERATED_CODEX_VERSION, gatewayVersion: "0.0.0-scenario", startedAt: "2026-01-01T00:00:00Z", upstreamRestarts: 0,
      hosts: [{ id: "local" }, { id: "chatgpt-poc" }, { id: "claude" }] } };
  }
  // 이 PC 의 확장과 저장소의 확장은 붙은 host 가 다르다.
  if (method === "akra/kernel/extensions/list") {
    return { result: (params as { kernel?: string }).kernel === "scenario-extensions"
      ? [extension("akra.storage-analysis", 1, "local_user", true)] : [extension("akra.tech-blog", 3, "repository", false)] };
  }
  return undefined;
}
