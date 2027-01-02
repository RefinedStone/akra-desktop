import { useEffect } from "react";

import { followOtherWindows, useUiStore } from "../session/uiStore";

/** 고른 밝기로 이 창을 그리고 main 에 알린다. 창의 바탕, 제목 막대, 운영체제의 메뉴도 같은 밝기가 된다. 본 창과 dot 창이 함께 쓴다. */
export function useTheme(): void {
  const theme = useUiStore((state) => state.theme), choice = useUiStore((state) => state.themeChoice);
  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    window.akra.settings.reportTheme(choice, getComputedStyle(document.body).backgroundColor);
  }, [theme, choice]);
  useEffect(followOtherWindows, []);
}
