// 화면 시나리오(plan 44)의 가짜 bridge 이다: Gateway 답, 기능 멤버, 구독의 생명주기, 단계.
import { readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

import { BASE_SCENARIO } from "../src/renderer/scenario/baseScenario";
import { createScenarioBridge, SCENARIO_MISSING, type Scenario } from "../src/renderer/scenario/scenarioBridge";
import { DesktopSession } from "../src/renderer/session/desktopSession";
import { desktopSessionStore } from "../src/renderer/session/desktopStore";

const scenario: Scenario = {
  label: "시험",
  stages: [
    { name: "first", expect: { testIds: ["home"] } },
    { name: "second", notifications: [{ method: "akra/test/changed", params: { value: 2 } }], expect: { text: ["둘째"] } },
  ],
  answer(method, params, stage) {
    if (method !== "akra/kernel/query") return undefined;
    const query = (params as { query?: { type?: string } }).query;
    return { result: { type: query?.type, stage } };
  },
  bridge: { "dots.getEnabled": true, gitStatus: (cwd: string) => ({ ok: false, message: `no git in ${cwd}` }) },
};

const settle = () => new Promise((resolve) => setTimeout(resolve, 5));

function received(runtime: ReturnType<typeof createScenarioBridge>): unknown[] {
  const messages: unknown[] = [];
  runtime.bridge.onMessage((text) => messages.push(JSON.parse(text)));
  return messages;
}

describe("createScenarioBridge", () => {
  it("answers one method by params and stage", async () => {
    const runtime = createScenarioBridge(scenario, BASE_SCENARIO, "second");
    const messages = received(runtime);
    runtime.bridge.send(JSON.stringify({ jsonrpc: "2.0", id: 1, method: "akra/kernel/query", params: { query: { type: "delegations" } } }));
    runtime.bridge.send(JSON.stringify({ jsonrpc: "2.0", id: 2, method: "akra/kernel/query", params: { query: { type: "delegation" } } }));
    await settle();
    expect(messages).toEqual([
      { jsonrpc: "2.0", id: 1, result: { type: "delegations", stage: "second" } },
      { jsonrpc: "2.0", id: 2, result: { type: "delegation", stage: "second" } },
    ]);
  });

  it("falls back to the base answer and reports a method without an answer", async () => {
    const runtime = createScenarioBridge(scenario, BASE_SCENARIO, null);
    const messages = received(runtime);
    runtime.bridge.send(JSON.stringify({ jsonrpc: "2.0", id: 1, method: "thread/list", params: {} }));
    runtime.bridge.send(JSON.stringify({ jsonrpc: "2.0", id: 2, method: "akra/unknown", params: {} }));
    await settle();
    expect(messages[0]).toMatchObject({ id: 1, result: { data: [] } });
    expect(messages[1]).toMatchObject({ id: 2, error: { code: -32601, message: `${SCENARIO_MISSING}: akra/unknown` } });
    expect(runtime.missing).toEqual(["akra/unknown"]);
  });

  it("does not answer notifications or replies to server requests", async () => {
    const runtime = createScenarioBridge(scenario, BASE_SCENARIO, null);
    const messages = received(runtime);
    runtime.bridge.send(JSON.stringify({ jsonrpc: "2.0", method: "initialized" }));
    runtime.bridge.send(JSON.stringify({ jsonrpc: "2.0", id: 7, result: {} }));
    await settle();
    expect(messages).toEqual([]);
  });

  it("uses fixture values, refuses a feature without one, and ignores notify members", async () => {
    const runtime = createScenarioBridge(scenario, BASE_SCENARIO, null);
    await expect(runtime.bridge.dots.getEnabled()).resolves.toBe(true);
    await expect(runtime.bridge.gitStatus("/work/app")).resolves.toEqual({ ok: false, message: "no git in /work/app" });
    await expect(runtime.bridge.gitPush("/work/app")).rejects.toThrow(`${SCENARIO_MISSING}: gitPush`);
    expect(runtime.bridge.settings.reportWorking(true, null)).toBeUndefined();
    expect(runtime.missing).toEqual(["gitPush"]);
    expect(runtime.calls.map((call) => call.path)).toEqual(["dots.getEnabled", "gitStatus", "gitPush", "settings.reportWorking"]);
  });

  it("returns a copy of a fixture value like IPC does", async () => {
    const runtime = createScenarioBridge(scenario, BASE_SCENARIO, null);
    const first = await runtime.bridge.settings.get();
    first.notifications.sound = !first.notifications.sound;
    expect((await runtime.bridge.settings.get()).notifications.sound).toBe(!first.notifications.sound);
  });

  it("returns an unsubscribe function for every subscription", () => {
    const runtime = createScenarioBridge(scenario, BASE_SCENARIO, null);
    const stop = runtime.bridge.settings.onOpen(() => undefined);
    const stopZoom = runtime.bridge.zoom.onChanged(() => undefined);
    expect(runtime.activeSubscriptions()).toEqual({ "settings.onOpen": 1, "zoom.onChanged": 1 });
    stop();
    stopZoom();
    expect(runtime.activeSubscriptions()).toEqual({});
  });

  it("connects on ready and sends the notifications of the stage", async () => {
    const runtime = createScenarioBridge(scenario, BASE_SCENARIO, "second");
    const states: unknown[] = [];
    runtime.bridge.onConnectionState((state) => states.push(state));
    const messages = received(runtime);
    runtime.bridge.ready();
    await settle();
    expect(states).toEqual([{ phase: "connected", endpoint: "scenario" }]);
    expect(messages).toEqual([{ jsonrpc: "2.0", method: "akra/test/changed", params: { value: 2 } }]);
  });

  it("opens the first stage when the stage name is unknown", () => {
    expect(createScenarioBridge(scenario, BASE_SCENARIO, "missing").stage.name).toBe("first");
  });

  it("keeps the session subscriptions when React mounts twice", () => {
    const runtime = createScenarioBridge(scenario, BASE_SCENARIO, null);
    const store = desktopSessionStore();
    const once = new DesktopSession(runtime.bridge, store, "test");
    once.start();
    const single = runtime.activeSubscriptions();
    once.stop();
    // StrictMode 는 효과를 한 번 지우고 다시 돌린다.
    const again = new DesktopSession(runtime.bridge, store, "test");
    again.start();
    expect(runtime.activeSubscriptions()).toEqual(single);
    again.stop();
    expect(runtime.activeSubscriptions()).toEqual({});
  });
});

describe("scenario types", () => {
  it("rejects wrong scenarios at compile time", () => {
    const stage = { name: "start", expect: { testIds: ["home"] } };
    // @ts-expect-error -- 단계가 하나 이상 있어야 한다.
    const noStage: Scenario = { label: "단계 없음", stages: [] };
    // @ts-expect-error -- 단계는 기대 화면을 적는다.
    const noExpect: Scenario = { label: "기대 없음", stages: [{ name: "start" }] };
    // @ts-expect-error -- `dots.getEnabled` 는 boolean 을 돌려준다.
    const wrongValue: Scenario = { label: "틀린 값", stages: [stage], bridge: { "dots.getEnabled": "yes" } };
    // @ts-expect-error -- 알림 멤버는 값을 받지 않는다.
    const notifyFixture: Scenario = { label: "알림 값", stages: [stage], bridge: { "settings.reportWorking": true } };
    // @ts-expect-error -- `gitStatus` 의 함수는 결과 모양을 돌려준다.
    const wrongFunction: Scenario = { label: "틀린 함수", stages: [stage], bridge: { gitStatus: () => ({ ok: "yes" }) } };
    expect([noStage, noExpect, wrongValue, notifyFixture, wrongFunction].map((scenario) => scenario.label)).toHaveLength(5);
  });
});

describe("product build", () => {
  it("does not build the scenario page", () => {
    // 시나리오는 `scenario.vite.config.mts` 로 `out/scenario` 에 따로 빌드한다. 제품 번들에 가짜 bridge 가 들어가지 않는다.
    const config = readFileSync(join(import.meta.dirname, "..", "electron.vite.config.mts"), "utf8");
    expect(config).not.toContain("scenario.html");
  });
});
