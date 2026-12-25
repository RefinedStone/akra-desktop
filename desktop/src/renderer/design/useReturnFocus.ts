import { type RefObject, useCallback, useEffect, useRef } from "react";

/**
 * `active` 인 동안 뜬 것(명령 창, 막대, 메뉴, 패널)이 사라져 포커스가 갈 곳이 없으면, 뜨기 전에 있던 곳으로 돌려준다.
 * 그곳이 없어졌거나 숨었으면 `fallback` 으로 간다. 사람이 다른 곳으로 옮긴 포커스는 가져오지 않는다.
 * 돌려준 함수는 사라지기 전에 미리 돌려준다. 이어서 여는 창이 그곳을 기억하게 할 때 쓴다.
 */
export function useReturnFocus(active: boolean, fallback?: RefObject<HTMLElement | null>): () => void {
  const previous = useRef<Element | null>(null);
  const shown = useRef(false);
  // `autoFocus` 는 effect 보다 먼저 포커스를 옮기므로 그릴 때 기억한다.
  if (active && !shown.current) previous.current = document.activeElement;
  shown.current = active;
  const giveBack = useCallback(() => {
    for (const target of [previous.current, fallback?.current]) {
      if (!(target instanceof HTMLElement) || target === document.body) continue;
      target.focus({ preventScroll: true });
      if (document.activeElement === target) return;
    }
  }, [fallback]);
  useEffect(() => {
    if (!active) return;
    return () => {
      const now = document.activeElement;
      // 지우지 않고 숨긴 것(터미널) 안의 포커스도 잃은 것이다.
      if (!now || now === document.body || !now.checkVisibility()) giveBack();
    };
  }, [active, giveBack]);
  return giveBack;
}
