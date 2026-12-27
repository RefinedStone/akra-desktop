// 화면 시나리오(plan 44)의 가짜 bridge 이다: Gateway 답, 기능 멤버, 구독의 생명주기, 단계.
import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";

import { describe, expect, it, vi } from "vitest";

import { BASE_SCENARIO } from "../src/renderer/scenario/baseScenario";
import { createScenarioBridge, SCENARIO_MISSING, type Scenario } from "../src/renderer/scenario/scenarioBridge";
import { answer, coreAt } from "../scenarios/example-variants/core";
import { DesktopSession } from "../src/renderer/session/desktopSession";
import { desktopSessionStore, useDesktopStore } from "../src/renderer/session/desktopStore";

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

/**
 * bridge 의 답과 단계 알림은 `setTimeout(0)` 을 두세 번 이어서 보낸다. 시간을 기다리면 바쁜 기계에서 순서가 바뀐다. 타이머를
 * 차례로 여러 번 돌리면 먼저 잡힌 타이머가 먼저 돈다.
 */
async function settle(): Promise<void> {
  for (let turn = 0; turn < 5; turn += 1) await new Promise((resolve) => setTimeout(resolve, 0));
}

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

  it("connects a remote host and answers it with its host id", async () => {
    const runtime = createScenarioBridge({ ...scenario, answer: (method, _params, stage, host) => ({ result: { method, stage, host } }) }, BASE_SCENARIO, null);
    const states: unknown[] = [];
    const remote: unknown[] = [];
    const local = received(runtime);
    runtime.bridge.remote.onConnectionState((host, state) => states.push([host, state.phase]));
    runtime.bridge.remote.onMessage((host, text) => remote.push([host, JSON.parse(text)]));
    runtime.bridge.remote.open("chatgpt-poc");
    runtime.bridge.remote.send("chatgpt-poc", JSON.stringify({ jsonrpc: "2.0", id: 7, method: "goal/readiness", params: {} }));
    runtime.bridge.remote.send("chatgpt-poc", JSON.stringify({ jsonrpc: "2.0", method: "initialized" }));
    await settle();
    expect(states).toEqual([["chatgpt-poc", "connected"]]);
    expect(remote).toEqual([["chatgpt-poc", { jsonrpc: "2.0", id: 7, result: { method: "goal/readiness", stage: "first", host: "chatgpt-poc" } }]]);
    expect(local).toEqual([]);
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
    expect(runtime.bridge.settings.reportWorking(true, null, false)).toBeUndefined();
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

  it("connects on ready and sends the notifications of the stage after the thread list", async () => {
    const runtime = createScenarioBridge(scenario, BASE_SCENARIO, "second");
    const states: unknown[] = [];
    runtime.bridge.onConnectionState((state) => states.push(state));
    const messages = received(runtime);
    runtime.bridge.ready();
    await settle();
    expect(states).toEqual([{ phase: "connected", endpoint: "scenario" }]);
    expect(messages).toEqual([]);
    runtime.bridge.send(JSON.stringify({ jsonrpc: "2.0", id: 1, method: "thread/list", params: {} }));
    runtime.bridge.send(JSON.stringify({ jsonrpc: "2.0", id: 2, method: "thread/list", params: {} }));
    await settle();
    const notifications = messages.filter((message) => (message as { method?: string }).method !== undefined);
    expect(notifications).toEqual([{ jsonrpc: "2.0", method: "akra/test/changed", params: { value: 2 } }]);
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

describe("stage notifications", () => {
  it("arrive once, after the first thread list, even after a StrictMode remount", async () => {
    vi.useFakeTimers();
    try {
      const started = { id: "stage-thread", cwd: "/stage", name: "단계 대화", preview: "", updatedAt: 1, ephemeral: false, parentThreadId: null, status: { type: "idle" } };
      const withThread: Scenario = {
        label: "단계 알림",
        stages: [{ name: "start", notifications: [{ method: "thread/started", params: { thread: started } }], expect: { text: ["단계 대화"] } }],
      };
      const runtime = createScenarioBridge(withThread, BASE_SCENARIO, null);
      const store = desktopSessionStore();
      const first = new DesktopSession(runtime.bridge, store, "test");
      first.start();
      first.stop();
      const second = new DesktopSession(runtime.bridge, store, "test");
      second.start();
      await vi.runAllTimersAsync();
      const sent = runtime.calls.filter((call) => call.path === "send").map((call) => call.args[0]);
      expect(sent.filter((method) => method === "initialize")).toHaveLength(1);
      const threads = useDesktopStore.getState().folders?.flatMap((folder) => folder.threads.map((thread) => thread.id));
      expect(threads).toEqual(["stage-thread"]);
      second.stop();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("variants", () => {
  const none = () => null;
  const withVariants: Scenario = {
    ...scenario,
    variants: [
      { id: "A", label: "A · 카드", slots: { main: none } },
      { id: "B", label: "B · 보드", slots: { "right-panel": none }, stages: { first: { steps: [], expect: { testIds: ["board"] } } } },
    ],
  };

  it("uses the stage of the variant when the variant sets one", () => {
    const runtime = createScenarioBridge(withVariants, BASE_SCENARIO, "first", "B");
    expect(runtime.variant?.id).toBe("B");
    expect(runtime.stage).toMatchObject({ name: "first", steps: [], expect: { testIds: ["board"] } });
    expect(runtime.stages.map((stage) => stage.expect)).toEqual([{ testIds: ["board"] }, { text: ["둘째"] }]);
    expect(runtime.steps.status).toBe("done");
  });

  it("opens the first variant by default and lists every variant with its slots", () => {
    for (const id of [null, "missing"]) {
      const runtime = createScenarioBridge(withVariants, BASE_SCENARIO, "first", id);
      expect(runtime.variant?.id).toBe("A");
      expect(runtime.stage.expect).toEqual({ testIds: ["home"] });
    }
    expect(createScenarioBridge(withVariants, BASE_SCENARIO, null).variants).toEqual([
      { id: "A", label: "A · 카드", slots: ["main"] },
      { id: "B", label: "B · 보드", slots: ["right-panel"] },
    ]);
  });

  it("rejects a variant stage that the scenario does not have", () => {
    const typo: Scenario = { ...scenario, variants: [{ id: "A", label: "A", slots: {}, stages: { frist: { steps: [], expect: { testIds: ["card"] } } } }] };
    expect(() => createScenarioBridge(typo, BASE_SCENARIO, null)).toThrow("variant A: no stage frist");
  });

  it("rejects an empty or repeated variant id", () => {
    const card = { stages: { first: { steps: [], expect: { testIds: ["card"] } } } };
    const board = { stages: { first: { steps: [], expect: { testIds: ["board"] } } } };
    const twice: Scenario = { ...scenario, variants: [{ id: "A", label: "A · 카드", slots: {}, ...card }, { id: "A", label: "A · 보드", slots: {}, ...board }] };
    expect(() => createScenarioBridge(twice, BASE_SCENARIO, null)).toThrow("variant: the id A is used twice");
    const empty: Scenario = { ...scenario, variants: [{ id: " ", label: "빈 id", slots: {}, ...card }] };
    expect(() => createScenarioBridge(empty, BASE_SCENARIO, null)).toThrow("variant: the id is empty");
  });

  it("is empty for a scenario without variants", () => {
    const runtime = createScenarioBridge(scenario, BASE_SCENARIO, null, "A");
    expect(runtime.variant).toBeNull();
    expect(runtime.variants).toEqual([]);
  });

  it("gives the variants the core values that the answer uses", async () => {
    const runtime = createScenarioBridge({ label: "예시", stages: [{ name: "waiting", expect: { testIds: ["home"] } }], answer }, BASE_SCENARIO, "waiting");
    const messages = received(runtime);
    runtime.bridge.send(JSON.stringify({ jsonrpc: "2.0", id: 1, method: "akra/kernel/query", params: { query: { type: "attention" } } }));
    await settle();
    expect(messages).toEqual([{ jsonrpc: "2.0", id: 1, result: { type: "attention", items: coreAt("waiting").attention } }]);
    expect(coreAt("waiting").attention).toHaveLength(2);
    expect(coreAt("quiet").attention).toEqual([]);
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
    const none = () => null;
    // @ts-expect-error -- 시안은 있는 자리에만 들어간다.
    const unknownSlot: Scenario = { label: "없는 자리", stages: [stage], variants: [{ id: "A", label: "A", slots: { footer: none } }] };
    // @ts-expect-error -- 시안이 단계를 바꾸면 `steps` 와 기대 화면을 같이 적는다.
    const noVariantExpect: Scenario = { label: "기대 없는 시안", stages: [stage], variants: [{ id: "A", label: "A", slots: {}, stages: { start: { steps: [] } } }] };
    // @ts-expect-error -- 시안이 쓰는 값은 core 값의 타입에 있어야 한다. 없으면 먼저 계약 타입과 core 값에 더한다.
    const notInCore: unknown = coreAt("waiting").delegations;
    expect([noStage, noExpect, wrongValue, notifyFixture, wrongFunction, unknownSlot, noVariantExpect].map((scenario) => scenario.label)).toHaveLength(7);
    expect(notInCore).toBeUndefined();
  });
});

describe("product build", () => {
  it("does not build the scenario page", () => {
    // 시나리오는 `scenario.vite.config.mts` 로 따로 빌드한다. 제품 번들에 가짜 bridge 가 들어가지 않는다.
    const config = readFileSync(join(import.meta.dirname, "..", "electron.vite.config.mts"), "utf8");
    expect(config).not.toContain("scenario.html");
  });

  it("does not let product code import scenario or variant code", () => {
    // 시안은 시나리오 진입점이 `Slot` 의 표로만 넣는다 (plan 44 R6). 제품 코드는 그 표를 채우지 않는다.
    const renderer = join(import.meta.dirname, "..", "src", "renderer");
    const product = (readdirSync(renderer, { recursive: true }) as string[])
      .filter((file) => /\.tsx?$/.test(file) && file.split(/[\\/]/)[0] !== "scenario" && !file.includes(".test."));
    const offenders = product.filter((file) => /from\s+["'][^"']*(\/scenarios?\/|\/scenario["'])/.test(readFileSync(join(renderer, file), "utf8")));
    expect(product.length).toBeGreaterThan(100);
    expect(offenders).toEqual([]);
    expect(readFileSync(join(renderer, "slots.ts"), "utf8")).toContain("createContext<SlotTable>({})");
  });

  it("keeps the scenario build and captures out of the packaged files", async () => {
    const desktop = join(import.meta.dirname, "..");
    // 패키징은 `out/**` 와 `package.json` 만 넣는다. 이 목록이 바뀌면 아래 폴더도 다시 본다.
    expect(readFileSync(join(desktop, "packaging", "package.mjs"), "utf8")).toContain('files: ["out/**", "package.json"]');
    const { default: config } = await import("../scenario.vite.config.mts");
    expect(relative(desktop, config.build?.outDir ?? "")).toBe(join("scenario-out", "build"));
    const capture = readFileSync(join(desktop, "scripts", "scenario-capture.mjs"), "utf8");
    expect(capture).toContain('join(desktopDir, "scenario-out", "captures"');
    expect(capture).not.toMatch(/join\(desktopDir, "out"/);
  });
});
