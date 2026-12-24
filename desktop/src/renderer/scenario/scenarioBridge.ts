// 화면 시나리오(plan 44)의 가짜 `window.akra` 이다. Gateway 도 main 의 IPC 도 쓰지 않는다. 시나리오 진입점에서만 쓴다.
import type { ComponentType, ReactNode } from "react";

import type { AkraBridge, ConnectionState } from "../../shared/bridge";
import type { PanelId } from "../extensions/panelDefinitions";
import type { SlotName } from "../slots";
import { BRIDGE_KINDS, type CallPath, type MemberAt } from "./bridgeKinds";

/** JSON-RPC 답 하나이다. */
export type GatewayAnswer = { result: unknown } | { error: { code: number; message: string; data?: unknown } };

/** 단계 하나이다. 단계마다 기대 화면을 적는다: 화면이 비어도 통과하는 것을 막는다. */
export interface ScenarioStage {
  name: string;
  /** 연결하지 못한 화면이다. 적으면 앱이 이 까닭으로 끊긴 채 있고 요청과 알림이 오가지 않는다. */
  blockedBy?: ConnectionState["cause"];
  /** 연결된 뒤에 보낼 Gateway 알림이다. `id` 가 있으면 답을 기다리는 서버 요청이다 (예: 명령 승인). */
  notifications?: readonly { id?: string; method: string; params?: unknown }[];
  /** 앱이 뜬 뒤에 차례로 할 일이다: `data-testid` 를 누르거나(예: 목록의 항목) 그것이 그림 범위에 오게 스크롤한다. */
  steps?: readonly ScenarioStep[];
  /** 이 단계에서 보여야 하는 글자와 `data-testid` 이다. 하나 이상 적는다. */
  expect: StageExpect;
}

export type ScenarioStep = { click: string } | { scroll: string };
export interface StageExpect {
  text?: readonly string[];
  testIds?: readonly string[];
}

/** 시안 컴포넌트가 받는 것이다. 값은 같은 폴더의 `core.ts` 에서 `stage` 로 읽는다. `children` 은 그 자리의 기존 화면이다. */
export interface VariantProps {
  stage: string;
  children?: ReactNode;
  /**
   * 시안의 단추가 단계를 바꾼다. 페이지를 그 단계로 다시 연다. `play` 이면 시안이 다음 단계로 저절로 넘기는 흐름이다
   * (예: "맡기기" 를 누른 뒤 dot 이 일하는 시간). 띠로 단계를 바꾸면 흐름이 멈춘다.
   */
  goTo?: (stage: string, play?: boolean) => void;
  /** 주소에 `play=1` 이 있다: 시안의 흐름 중이다. */
  playing?: boolean;
}

/** 기획의 시안 하나이다 (plan 44 §5.3). 시안들은 단계의 core 값과 알림을 같이 쓴다. */
export interface ScenarioVariant {
  /** 예: `A` */
  id: string;
  /** 띠에 보일 이름이다. 예: "A · 대화 안의 카드" */
  label: string;
  /** 자리의 이름에서 시안 컴포넌트로 가는 표이다. */
  slots: { readonly [N in SlotName]?: ComponentType<VariantProps> };
  /**
   * 단계마다 이 시안의 `steps` 와 기대 화면이다. 적지 않은 단계는 단계의 것을 쓴다. 기존 화면의 단추가 이 시안에 없으면
   * 그 단계를 적는다. 누를 것이 없으면 `steps: []` 이다.
   */
  stages?: { readonly [stage: string]: { steps: readonly ScenarioStep[]; expect: StageExpect } };
}

type Fixture<F> = F extends (...args: infer A) => Promise<infer R> ? R | ((...args: A) => R | Promise<R>) : never;

/** main 이 답하던 기능 멤버의 가짜 값이다. 경로는 `settings.get` 처럼 쓴다. 함수이면 인자를 받아 값을 돌려준다. */
export type BridgeFixtures = { [P in CallPath<AkraBridge>]?: Fixture<MemberAt<AkraBridge, P>> };

export interface Scenario {
  /** 화면 위 띠에 보일 이름이다. 예: "plan 43 · dot 위임 (시나리오)" */
  label: string;
  /** 단계 목록이다. 첫 단계가 기본이다. */
  stages: readonly [ScenarioStage, ...ScenarioStage[]];
  /**
   * 요청 하나의 답이다. 답이 없으면 기본 답을 쓰고, 그것도 없으면 JSON-RPC 오류이다. `host` 는 `local` 이거나 원격 호스트의
   * id 이다. 원격 호스트를 보이려면 `akra/gateway/info` 의 답에 `hosts` 를 넣고 `ui.remoteWriteHosts` 를 적는다.
   */
  answer?(method: string, params: unknown, stage: string, host: string): GatewayAnswer | undefined;
  bridge?: BridgeFixtures;
  /** 앱을 띄우기 전에 놓을 화면 상태이다. 예: 연 옆 패널, 고른 작업 폴더. */
  ui?: ScenarioUi;
  /** 기획의 시안이다. 있으면 띠에서 바꾸어 보고, 캡처는 시안마다 단계마다 찍는다. 첫 시안이 기본이다. */
  variants?: readonly [ScenarioVariant, ...ScenarioVariant[]];
}

/** `useUiStore` 의 같은 이름 칸에 놓는다. */
interface ScenarioUi {
  panel?: PanelId;
  panelMaximized?: boolean;
  homeCwd?: string;
  remoteWriteHosts?: string[];
}

/** 모든 시나리오의 바탕이다: 첫 접속과 앱 시작이 부르는 것의 답이다. */
export interface ScenarioBase {
  answer(method: string, params: unknown): GatewayAnswer | undefined;
  bridge: BridgeFixtures;
}

interface ScenarioCall {
  path: string;
  args: unknown[];
}

export interface ScenarioRuntime {
  readonly bridge: AkraBridge;
  /** 띠에 보이는 시나리오 이름이다. */
  readonly label: string;
  /** 지금 단계이다. 시안이 있으면 그 시안의 `steps` 와 기대 화면을 쓴다. */
  readonly stage: ScenarioStage;
  /** 시나리오의 모든 단계이다 (지금 시안의 것). 캡처 도구가 단계를 차례로 연다. */
  readonly stages: readonly ScenarioStage[];
  /** 지금 시안이다. 시안이 없는 시나리오는 null 이다. */
  readonly variant: ScenarioVariant | null;
  /** 시나리오의 모든 시안의 id, 이름, 쓰는 자리이다. */
  readonly variants: readonly { id: string; label: string; slots: readonly string[] }[];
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

function stageOf(scenario: Scenario, name: string | null): ScenarioStage {
  return scenario.stages.find((stage) => stage.name === name) ?? scenario.stages[0];
}

/** 이름의 시안이다. 없는 이름이면 첫 시안이다. 시안이 없는 시나리오는 null 이다. */
function variantOf(scenario: Scenario, id: string | null): ScenarioVariant | null {
  return scenario.variants?.find((variant) => variant.id === id) ?? scenario.variants?.[0] ?? null;
}

/** 시안의 `steps` 와 기대 화면을 단계에 덮는다. */
function forVariant(stage: ScenarioStage, variant: ScenarioVariant | null): ScenarioStage {
  const own = variant?.stages?.[stage.name];
  return own ? { ...stage, steps: own.steps, expect: own.expect } : stage;
}

export function createScenarioBridge(scenario: Scenario, base: ScenarioBase, stageName: string | null, variantId: string | null = null): ScenarioRuntime {
  // 시안의 단계 이름이 틀리면 조용히 단계의 기대 화면을 쓰게 된다. 그러면 시안의 화면을 확인하지 않고 통과한다.
  // id 가 비거나 겹쳐도 같다: 캡처는 id 로 시안을 열므로 둘째 시안을 확인하지 않는다.
  const ids = (scenario.variants ?? []).map((each) => each.id);
  if (ids.some((id) => id.trim() === "")) throw new Error("variant: the id is empty");
  const repeated = ids.filter((id, index) => ids.indexOf(id) !== index);
  if (repeated.length) throw new Error(`variant: the id ${[...new Set(repeated)].join(", ")} is used twice`);
  for (const each of scenario.variants ?? []) {
    const unknown = Object.keys(each.stages ?? {}).filter((name) => !scenario.stages.some((stage) => stage.name === name));
    if (unknown.length) throw new Error(`variant ${each.id}: no stage ${unknown.join(", ")}`);
  }
  const variant = variantOf(scenario, variantId);
  const stage = forVariant(stageOf(scenario, stageName), variant);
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
      emit("onMessage", JSON.stringify({ jsonrpc: "2.0", id: notification.id, method: notification.method, params: notification.params ?? {} }));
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
  const answerOf = (method: string, params: unknown, host = "local"): GatewayAnswer => {
    const found = scenario.answer?.(method, params, stage.name, host) ?? base.answer(method, params);
    if (found) return found;
    // kernel 은 method 하나(`akra/kernel/query`)로 여러 query 를 받는다. 무엇이 빠졌는지 보이게 query 의 종류를 붙인다.
    const kind = (params as { query?: { type?: unknown } } | null)?.query?.type;
    missing.push(typeof kind === "string" ? `${method} ${kind}` : method);
    return { error: { code: METHOD_NOT_FOUND, message: `${SCENARIO_MISSING}: ${method}` } };
  };

  const bridge = build(BRIDGE_KINDS, "") as unknown as AkraBridge;
  /** 요청만 돌려준다. 알림과 서버 요청의 답은 받기만 한다. */
  const requestIn = (path: string, text: string) => {
    const { id, method, params } = JSON.parse(text) as { id?: unknown; method?: unknown; params?: unknown };
    calls.push({ path, args: [method ?? null] });
    return id === undefined || id === null || typeof method !== "string" ? null : { id, method, params };
  };
  bridge.send = (text: string) => {
    const request = requestIn("send", text);
    if (request) reply(request.id, request.method, answerOf(request.method, request.params));
  };
  bridge.remote.open = (host: string) => {
    calls.push({ path: "remote.open", args: [host] });
    later(() => emit("remote.onConnectionState", host, { phase: "connected", endpoint: SCENARIO_ENDPOINT }));
  };
  bridge.remote.send = (host: string, text: string) => {
    const request = requestIn("remote.send", text);
    if (!request) return;
    const answer = JSON.stringify({ jsonrpc: "2.0", id: request.id, ...answerOf(request.method, request.params, host) });
    later(() => emit("remote.onMessage", host, answer));
  };
  bridge.ready = () => {
    calls.push({ path: "ready", args: [] });
    generation += 1;
    stagePending = true;
    later(() => emit("onConnectionState", stage.blockedBy
      ? { phase: "disconnected", endpoint: SCENARIO_ENDPOINT, retryInMs: 8_000, cause: stage.blockedBy }
      : { phase: "connected", endpoint: SCENARIO_ENDPOINT }));
  };

  return {
    bridge,
    label: scenario.label,
    stage,
    stages: scenario.stages.map((each) => forVariant(each, variant)),
    variant,
    variants: (scenario.variants ?? []).map(({ id, label, slots }) => ({ id, label, slots: Object.keys(slots) })),
    calls,
    missing,
    activeSubscriptions: () => Object.fromEntries([...listeners].filter(([, set]) => set.size > 0).map(([path, set]) => [path, set.size])),
    steps: { status: stage.steps?.length ? "running" : "done" },
  };
}
