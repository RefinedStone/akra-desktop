// Akra 가 일을 맡기는 곳이다. 위에서부터 먼저 맡긴다. 지금 부르는 것은 dot 과 Codex 이고, 나머지는 자리만 있다.
import { create } from "zustand";

export const ENGINES = [
  { id: "dot", name: "dot", hint: "가장 먼저 맡깁니다. 내 이름으로 dot 방에 말합니다.", ready: true },
  { id: "codex", name: "Codex", hint: "dot 이 못 할 때 이어받고, dot 이 만든 것을 확인합니다. Codex 사용량을 씁니다.", ready: true },
  { id: "claude", name: "Claude", hint: "아직 부르지 않습니다.", ready: false },
  { id: "tunnel", name: "Tunnel", hint: "ChatGPT 가 이 컴퓨터의 도구로 일합니다. 아직 부르지 않습니다.", ready: false },
] as const;
type EngineId = (typeof ENGINES)[number]["id"];

/** 시안은 dot 을 켠 채로 시작한다. 제품의 처음 값은 dot 꺼짐, Codex 켜짐이다. */
export const useEngines = create<{ readonly on: readonly EngineId[] }>(() => ({ on: ["dot", "codex"] }));
export function setEngine(id: EngineId, enabled: boolean): void {
  if (!ENGINES.some((each) => each.id === id && each.ready)) return;
  useEngines.setState(({ on }) => ({ on: enabled ? [...on.filter((each) => each !== id), id] : on.filter((each) => each !== id) }));
}
