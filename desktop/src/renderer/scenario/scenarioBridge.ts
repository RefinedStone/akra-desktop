// 화면 시나리오(plan 44)의 가짜 `window.akra` 이다. Gateway 도 main 의 IPC 도 쓰지 않는다. 시나리오 진입점에서만 쓴다.
import type { AkraBridge } from "../../shared/bridge";
import type { PanelId } from "../extensions/panelDefinitions";
import { BRIDGE_KINDS, type CallPath, type MemberAt } from "./bridgeKinds";

/** JSON-RPC 답 하나이다. */
export type GatewayAnswer = { result: unknown } | { error: { code: number; message: string; data?: unknown } };

/** 단계 하나이다. 단계마다 기대 화면을 적는다: 화면이 비어도 통과하는 것을 막는다. */
export interface ScenarioStage {
  name: string;
  /** 연결된 뒤에 보낼 Gateway 알림이다. */
  notifications?: readonly { method: string; params?: unknown }[];
  /** 앱이 뜬 뒤에 차례로 할 일이다: `data-testid` 를 누르거나(예: 목록의 항목) 그것이 그림 범위에 오게 스크롤한다. */
  steps?: readonly ({ click: string } | { scroll: string })[];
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
  /** 앱을 띄우기 전에 놓을 화면 상태이다. 예: 연 옆 패널, 고른 작업 폴더. */
  ui?: ScenarioUi;
}

/** `useUiStore` 의 같은 이름 칸에 놓는다. */
export interface ScenarioUi {
  panel?: PanelId;
  homeCwd?: string;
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
  /** 띠에 보이는 시나리오 이름이다. */
  readonly label: string;
  readonly stage: ScenarioStage;
  /** 시나리오의 모든 단계이다. 캡처 도구가 단계를 차례로 연다. */
  readonly stages: readonly ScenarioStage[];
  /** bridge 의 호출 기록이다 (구독 제외). */
  readonly calls: ScenarioCall[];
  /** 답이 없던 Gateway method 와 bridge 경로이다. */
  readonly missing: string[];
  /** 지금 살아 있는 구독의 수이다. 경로마다 센다. */
  activeSubscriptions(): Record<string, number>;
  /** 단계의 `steps` 를 다 눌렀는지이다. 캡처 도구가 기다린다. */
  steps: { status: "running" | "done" | "failed"; detail?: string };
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

  // `ready()` 마다 연결 세대가 바뀐다. 이전 세대의 예약(StrictMode 가 지운 앱의 것)은 버린다.
  let generation = 0;
  let stagePending = false;
  const later = (run: () => void) => {
    const current = generation;
    setTimeout(() => {
      if (current === generation) run();
    }, 0);
  };
  const sendStage = () => {
    for (const notification of stage.notifications ?? []) {
      emit("onMessage", JSON.stringify({ jsonrpc: "2.0", method: notification.method, params: notification.params ?? {} }));
    }
  };
  const reply = (id: unknown, method: string, answer: GatewayAnswer) => {
    const text = JSON.stringify({ jsonrpc: "2.0", id, ...answer });
    // 단계 알림은 앱이 대화 목록의 마지막 쪽을 받아 처리한 뒤에 보낸다. 그 전에 보내면 목록이 알림의 결과를 덮는다.
    const listDone = method === "thread/list" && !("result" in answer && (answer.result as { nextCursor?: unknown } | null)?.nextCursor);
    later(() => {
      emit("onMessage", text);
      if (listDone && stagePending) {
        stagePending = false;
        later(sendStage);
      }
    });
  };
  const answerOf = (method: string, params: unknown): GatewayAnswer => {
    const found = scenario.answer?.(method, params, stage.name) ?? base.answer(method, params);
    if (found) return found;
    // kernel 은 method 하나(`akra/kernel/query`)로 여러 query 를 받는다. 무엇이 빠졌는지 보이게 query 의 종류를 붙인다.
    const kind = (params as { query?: { type?: unknown } } | null)?.query?.type;
    missing.push(typeof kind === "string" ? `${method} ${kind}` : method);
    return { error: { code: METHOD_NOT_FOUND, message: `${SCENARIO_MISSING}: ${method}` } };
  };

  const bridge = build(BRIDGE_KINDS, "") as unknown as AkraBridge;
  bridge.send = (text: string) => {
    const message = JSON.parse(text) as { id?: unknown; method?: unknown; params?: unknown };
    calls.push({ path: "send", args: [message.method ?? null] });
    // 요청에만 답한다. 알림과 서버 요청의 답은 받기만 한다.
    if (message.id === undefined || message.id === null || typeof message.method !== "string") return;
    reply(message.id, message.method, answerOf(message.method, message.params));
  };
  bridge.ready = () => {
    calls.push({ path: "ready", args: [] });
    generation += 1;
    stagePending = true;
    later(() => emit("onConnectionState", { phase: "connected", endpoint: SCENARIO_ENDPOINT }));
  };

  return {
    bridge,
    label: scenario.label,
    stage,
    stages: scenario.stages,
    calls,
    missing,
    activeSubscriptions: () => Object.fromEntries([...listeners].filter(([, set]) => set.size > 0).map(([path, set]) => [path, set.size])),
    steps: { status: stage.steps?.length ? "running" : "done" },
  };
}
