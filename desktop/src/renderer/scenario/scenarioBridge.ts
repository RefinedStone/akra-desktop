// 화면 시나리오(plan 44)의 가짜 `window.akra` 이다. Gateway 도 main 의 IPC 도 쓰지 않는다. 시나리오 진입점에서만 쓴다.
import type { AkraBridge } from "../../shared/bridge";
import { BRIDGE_KINDS, type CallPath, type MemberAt } from "./bridgeKinds";

/** JSON-RPC 답 하나이다. */
export type GatewayAnswer = { result: unknown } | { error: { code: number; message: string; data?: unknown } };

/** 단계 하나이다. 단계마다 기대 화면을 적는다: 화면이 비어도 통과하는 것을 막는다. */
export interface ScenarioStage {
  name: string;
  /** 연결된 뒤에 보낼 Gateway 알림이다. */
  notifications?: readonly { method: string; params?: unknown }[];
  /** 이 단계에서 보여야 하는 글자와 `data-testid` 이다. 하나 이상 적는다. */
  expect: { text?: readonly string[]; testIds?: readonly string[] };
}

type Fixture<F> = F extends (...args: infer A) => Promise<infer R> ? R | ((...args: A) => R | Promise<R>) : never;

/** main 이 답하던 기능 멤버의 가짜 값이다. 경로는 `settings.get` 처럼 쓴다. 함수이면 인자를 받아 값을 돌려준다. */
export type BridgeFixtures = { [P in CallPath<AkraBridge>]?: Fixture<MemberAt<AkraBridge, P>> };

export interface Scenario {
  /** 화면 위 띠에 보일 이름이다. 예: "plan 43 · dot 위임 (시나리오)" */
  label: string;
  /** 단계 목록이다. 첫 단계가 기본이다. */
  stages: readonly [ScenarioStage, ...ScenarioStage[]];
  /** 요청 하나의 답이다. 답이 없으면 기본 답을 쓰고, 그것도 없으면 JSON-RPC 오류이다. */
  answer?(method: string, params: unknown, stage: string): GatewayAnswer | undefined;
  bridge?: BridgeFixtures;
}

/** 모든 시나리오의 바탕이다: 첫 접속과 앱 시작이 부르는 것의 답이다. */
export interface ScenarioBase {
  answer(method: string, params: unknown): GatewayAnswer | undefined;
  bridge: BridgeFixtures;
}

export interface ScenarioCall {
  path: string;
  args: unknown[];
}

export interface ScenarioRuntime {
  readonly bridge: AkraBridge;
  readonly stage: ScenarioStage;
  /** 시나리오의 모든 단계이다. 캡처 도구가 단계를 차례로 연다. */
  readonly stages: readonly ScenarioStage[];
  /** bridge 의 호출 기록이다 (구독 제외). */
  readonly calls: ScenarioCall[];
  /** 답이 없던 Gateway method 와 bridge 경로이다. */
  readonly missing: string[];
  /** 지금 살아 있는 구독의 수이다. 경로마다 센다. */
  activeSubscriptions(): Record<string, number>;
}

export const SCENARIO_MISSING = "scenario_missing";
const METHOD_NOT_FOUND = -32601;
const SCENARIO_ENDPOINT = "scenario";

type Listener = (...args: unknown[]) => void;
type KindTree = { readonly [key: string]: string | KindTree };

export function stageOf(scenario: Scenario, name: string | null): ScenarioStage {
  return scenario.stages.find((stage) => stage.name === name) ?? scenario.stages[0];
}

export function createScenarioBridge(scenario: Scenario, base: ScenarioBase, stageName: string | null): ScenarioRuntime {
  const stage = stageOf(scenario, stageName);
  const calls: ScenarioCall[] = [];
  const missing: string[] = [];
  const listeners = new Map<string, Set<Listener>>();
  const fixtures: Record<string, unknown> = { ...base.bridge, ...scenario.bridge };

  const emit = (path: string, ...args: unknown[]) => {
    for (const listener of [...(listeners.get(path) ?? [])]) listener(...args);
  };
  const subscribe = (path: string) => (listener: Listener) => {
    const set = listeners.get(path) ?? new Set<Listener>();
    listeners.set(path, set);
    set.add(listener);
    return () => {
      set.delete(listener);
    };
  };
  const notify = (path: string) => (...args: unknown[]) => {
    calls.push({ path, args });
  };
  const call = (path: string) => (...args: unknown[]) => {
    calls.push({ path, args });
    if (!(path in fixtures)) {
      missing.push(path);
      return Promise.reject(new Error(`${SCENARIO_MISSING}: ${path}`));
    }
    const fixture = fixtures[path];
    // IPC 처럼 복사본을 준다: 앱이 받은 값을 바꿔도 시나리오의 값은 그대로이다.
    return Promise.resolve()
      .then(() => (typeof fixture === "function" ? (fixture as Listener)(...args) : fixture))
      .then((value) => structuredClone(value));
  };
  const build = (kinds: KindTree, prefix: string): Record<string, unknown> =>
    Object.fromEntries(
      Object.entries(kinds).map(([key, kind]) => {
        const path = prefix + key;
        if (typeof kind !== "string") return [key, build(kind, `${path}.`)];
        return [key, kind === "subscribe" ? subscribe(path) : kind === "call" ? call(path) : notify(path)];
      }),
    );

  const reply = (id: unknown, answer: GatewayAnswer) => {
    const text = JSON.stringify({ jsonrpc: "2.0", id, ...answer });
    setTimeout(() => emit("onMessage", text), 0);
  };
  const answerOf = (method: string, params: unknown): GatewayAnswer => {
    const found = scenario.answer?.(method, params, stage.name) ?? base.answer(method, params);
    if (found) return found;
    missing.push(method);
    return { error: { code: METHOD_NOT_FOUND, message: `${SCENARIO_MISSING}: ${method}` } };
  };

  const bridge = build(BRIDGE_KINDS, "") as unknown as AkraBridge;
  bridge.send = (text: string) => {
    const message = JSON.parse(text) as { id?: unknown; method?: unknown; params?: unknown };
    calls.push({ path: "send", args: [message.method ?? null] });
    // 요청에만 답한다. 알림과 서버 요청의 답은 받기만 한다.
    if (message.id === undefined || message.id === null || typeof message.method !== "string") return;
    reply(message.id, answerOf(message.method, message.params));
  };
  bridge.ready = () => {
    calls.push({ path: "ready", args: [] });
    setTimeout(() => {
      emit("onConnectionState", { phase: "connected", endpoint: SCENARIO_ENDPOINT });
      for (const notification of stage.notifications ?? []) {
        emit("onMessage", JSON.stringify({ jsonrpc: "2.0", method: notification.method, params: notification.params ?? {} }));
      }
    }, 0);
  };

  return {
    bridge,
    stage,
    stages: scenario.stages,
    calls,
    missing,
    activeSubscriptions: () => Object.fromEntries([...listeners].filter(([, set]) => set.size > 0).map(([path, set]) => [path, set.size])),
  };
}
