// plan 52 의 값 층이다 (plan 44 §5.2): 설정 창이 가장 긴 때이다. 원격 호스트 둘과 확장 둘이 있다. 새 core 칸은 없다.
// 확장과 위임의 켜기·끄기는 여기서 상태를 바꾼다. 페이지를 다시 열면 처음 값으로 돌아간다.
import type { ExtensionManifest } from "../../src/renderer/extensions/extensionState";
import type { BridgeFixtures, GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";
import type { DelegatedChatSettingsState } from "../../src/shared/delegatedChatSettings";
import { GENERATED_CODEX_VERSION } from "../../src/shared/protocol/version";
import { DEFAULT_SETTINGS, mergeSettings } from "../../src/shared/settings";

export const WORKSPACE = "/work/shop-web";
const extension = (id: string, version: number, scope: ExtensionManifest["scope"], enabled: boolean): ExtensionManifest =>
  ({ id, version, scope, enabled, desired_enabled: enabled, compatible: true, lifecycle: enabled ? "enabled" : "disabled", revision: 1, generation: 0 });
let extensions = [extension("akra.storage-analysis", 1, "local_user", true), extension("akra.tech-blog", 3, "repository", false)];

/** 확장을 켜거나 끈다. 다음 목록에 바뀐 상태와 새 revision 이 나온다. */
function configure(id: string, input: { enabled: boolean; expected_revision: number }): GatewayAnswer {
  const old = extensions.find((item) => item.id === id);
  if (!old || old.revision !== input.expected_revision) return { error: { code: -32000, message: "확장 상태가 바뀌었습니다." } };
  const next = { ...extension(id, old.version, old.scope, input.enabled), revision: old.revision + 1 };
  extensions = extensions.map((item) => (item === old ? next : item));
  return { result: next };
}

export function answer(method: string, params: unknown): GatewayAnswer | undefined {
  if (method === "akra/gateway/info") {
    return { result: { codexVersion: GENERATED_CODEX_VERSION, gatewayVersion: "0.0.0-scenario", startedAt: "2026-01-01T00:00:00Z", upstreamRestarts: 0,
      hosts: [{ id: "local" }, { id: "chatgpt-poc" }, { id: "claude" }] } };
  }
  // 이 PC 의 확장과 저장소의 확장은 붙은 host 가 다르다.
  if (method === "akra/kernel/extensions/list") {
    const scope = (params as { kernel?: string }).kernel === "scenario-extensions" ? "local_user" : "repository";
    return { result: extensions.filter((item) => item.scope === scope) };
  }
  if (method === "akra/kernel/extensions/call") {
    const call = params as { extension: string; action: string; input: { enabled: boolean; expected_revision: number } };
    return call.action === "configure" ? configure(call.extension, call.input) : undefined;
  }
  return undefined;
}

let delegated: DelegatedChatSettingsState = { enabled: false, active: false, reason: "disabled", revision: 0 };
let settings = DEFAULT_SETTINGS;
export const bridge: BridgeFixtures = {
  "delegatedChat.state": () => delegated,
  "delegatedChat.enabled": () => delegated.active,
  "delegatedChat.setEnabled": (enabled) => (delegated = { enabled, active: enabled, reason: enabled ? null : "disabled", revision: delegated.revision + 1 }),
  "settings.get": () => settings,
  "settings.set": (patch) => (settings = mergeSettings(settings, patch)),
};
