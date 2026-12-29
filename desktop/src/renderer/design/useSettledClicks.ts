import { type RefObject, useLayoutEffect, useRef } from "react";

/**
 * `key` 가 바뀌면 단추의 자리도 바뀐다. 그 뒤 0.5초 동안 마우스를 받지 않는다.
 * 두 번 누르기나 누르려는 순간에 온 요청이, 읽지 않은 요청에 답하지 않게 한다. 키보드는 그대로이다.
 * 안쪽만 쉰다. 칸은 클릭을 받아서 뒤에 있는 것을 누르지 않게 한다.
 */
export function useSettledClicks(key: string): RefObject<HTMLDivElement | null> {
  const area = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (key) for (const child of area.current?.children ?? []) child.animate([{ pointerEvents: "none" }, { pointerEvents: "none" }], 500);
  }, [key]);
  return area;
}
