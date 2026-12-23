// "안 본 파일만" 의 선택이다 (plan 49). 창을 다시 열어도 남는다.
import { useState } from "react";

const KEY = "akra.review.unreadOnly";

function stored(): boolean {
  try {
    return window.localStorage.getItem(KEY) === "1";
  } catch {
    return false;
  }
}

export function useUnreadOnly(): readonly [boolean, (on: boolean) => void] {
  const [on, set] = useState(stored);
  return [on, (next) => {
    set(next);
    try {
      window.localStorage.setItem(KEY, next ? "1" : "0");
    } catch {
      // 저장하지 못하면 이 창에서만 바뀐다.
    }
  }];
}
