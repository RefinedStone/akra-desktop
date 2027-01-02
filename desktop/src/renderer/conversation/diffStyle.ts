// diff 의 모양이다 (P-12): 한 줄로 볼지 좌우로 볼지, 긴 줄을 바꿔 볼지. 모든 diff 가 같은 값을 쓴다. 창을 다시 열어도 남는다.
import { useSyncExternalStore } from "react";

export type DiffStyle = "split" | "unified";

/** 저장하지 못하면 이 창에서만 바뀐다. 저장한 것이 없으면 `values` 의 첫 값이다. */
function savedChoice<T extends string>(key: string, values: readonly [T, ...T[]]) {
  const listeners = new Set<() => void>();
  let current = values[0];
  try { current = values.find((value) => value === window.localStorage.getItem(key)) ?? current; } catch { /* 첫 값이다. */ }
  const subscribe = (listener: () => void) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  };
  return {
    set(value: T): void {
      current = value;
      try { window.localStorage.setItem(key, value); } catch { /* 이 창에서만 바뀐다. */ }
      listeners.forEach((listener) => listener());
    },
    use: (): T => useSyncExternalStore(subscribe, () => current),
  };
}

const style = savedChoice<DiffStyle>("akra.diffStyle", ["split", "unified"]);
export const setDiffStyle = style.set;
export const useDiffStyle = style.use;

const longLines = savedChoice("akra.diffLongLines", ["scroll", "wrap"]);
export const setDiffWrap = (wrap: boolean): void => longLines.set(wrap ? "wrap" : "scroll");
export const useDiffWrap = (): boolean => longLines.use() === "wrap";
