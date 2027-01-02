// Akra 가 일을 맡기는 곳과 그 특성이다. 코드는 이 표로 거르고, 같은 표를 Akra 의 입력에도 넣는다. 지금 부르는 것은 dot 과 Codex 이다.
import { create } from "zustand";

export const ENGINES = [
  { id: "dot", name: "dot", ready: true, returns: false, talks: false, ships: true, hint: "직접 만들고 PR 까지 올리는 일과 조사를 먼저 맡깁니다. 답을 기다리지 않고 PR 을 보고 확인합니다. 내 이름으로 dot 방에 말합니다." },
  { id: "codex", name: "Codex", ready: true, returns: true, talks: true, ships: true, hint: "기획과 검토를 합니다. dot 이 못 하면 직접 만들고 PR 까지 올립니다. Codex 사용량을 씁니다." },
  { id: "claude", name: "Claude", ready: false, returns: true, talks: true, ships: true, hint: "Codex 와 같은 일을 맡을 수 있습니다. 아직 부르지 않습니다." },
  { id: "tunnel", name: "Tunnel", ready: false, returns: false, talks: false, ships: false, hint: "ChatGPT 가 이 컴퓨터의 도구로 일합니다. 결과를 보장하지 않습니다. 아직 부르지 않습니다." },
] as const;
type EngineId = (typeof ENGINES)[number]["id"];

/** 일마다 꼭 필요한 특성이다. `returns` 결과가 돌아옴, `talks` 도중에 주고받음, `ships` 직접 만들고 PR 까지 감. 만들기는 PR 로, 조사는 출처로 확인하므로 답이 돌아오지 않아도 된다. */
const NEEDS = { plan: ["returns", "talks"], review: ["returns"], build: ["ships"], research: [] } as const satisfies Record<string, readonly ("returns" | "talks" | "ships")[]>;
/** 켜져 있고 그 일을 할 수 있는 곳이다. 앞의 것을 먼저 부른다. */
export const canDo = (work: keyof typeof NEEDS, on: readonly EngineId[]): readonly EngineId[] => ENGINES.filter((each) => each.ready && on.includes(each.id) && NEEDS[work].every((need) => each[need])).map((each) => each.id);

/** 제품에서는 app-server 의 `model/list` 가 준다. */
export const MODELS: readonly string[] = ["gpt-6.2-sol", "gpt-6.3-astra", "gpt-6-luna"];
export const EFFORTS: readonly string[] = ["low", "medium", "high", "xhigh"];
interface Choice { readonly model: string; readonly effort: string }

/** 시안은 dot 을 켠 채로 시작한다. 제품의 처음 값은 dot 꺼짐, Codex 켜짐, 기획 자동이다. */
export const useEngines = create<{ readonly on: readonly EngineId[]; readonly plan: Choice | null }>(() => ({ on: ["dot", "codex"], plan: null }));
export function setEngine(id: EngineId, enabled: boolean): void {
  if (!ENGINES.some((each) => each.id === id && each.ready)) return;
  useEngines.setState(({ on }) => ({ on: enabled ? [...on.filter((each) => each !== id), id] : on.filter((each) => each !== id) }));
}
/** null 이면 자동이다: Akra 가 문제의 어려움을 보고 고른다. */
export function setPlanChoice(plan: Choice | null): void { useEngines.setState({ plan }); }
