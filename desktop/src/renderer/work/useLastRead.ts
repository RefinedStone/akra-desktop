// 업무 패널의 목록이다. 읽는 데 몇 초가 걸리므로, 다시 읽는 동안과 패널을 다시 열었을 때 마지막으로 읽은 것을 그 자리에서 보인다.
// 이슈를 고치고 돌아올 때도 목록이 처음부터 시작하지 않는다. 앱을 끄면 잊는다.
import { type RefCallback, type UIEvent, useCallback, useEffect, useRef, useState } from "react";
import { GH_LOGIN } from "../../shared/githubHandoff";
import { whenTerminalSettles } from "../terminal/terminalSettled";

interface Kept { value: unknown; read: number; top: number }

/** 목록마다 마지막으로 읽은 것이다. 열쇠에 Project 나 연결이 들어가므로 다른 계정의 목록을 보이지 않는다. */
const kept = new Map<string, Kept>();
/** 패널을 닫아도 읽기는 끝난다. 먼저 시작해서 늦게 끝난 읽기가 새 목록을 덮지 않게 한다. */
let started = 0;

/** `key` 가 null 이면 읽을 것이 없다. `scroll` 은 목록이 있는 스크롤 상자에 준다. */
export function useLastRead<T>(key: string | null, read: () => Promise<T>) {
  const [reading, setReading] = useState(true);
  const [failure, setFailure] = useState<{ key: string; text: string } | null>(null);
  const latest = useRef(0);
  const refresh = () => {
    if (key === null) return;
    const number = latest.current = ++started;
    setReading(true);
    void read().then((value) => {
      const last = kept.get(key);
      if (number > (last?.read ?? 0)) kept.set(key, { value, read: number, top: last?.top ?? 0 });
      return null;
    }, (error: unknown) => ({ key, text: error instanceof Error ? error.message : String(error) })).then((failed) => {
      if (latest.current !== number) return;
      setFailure(failed);
      setReading(false);
    });
  };
  useEffect(() => {
    refresh();
    return () => { latest.current = 0; };
  }, [key]);
  // 앱은 토큰을 다루지 않으므로 사람이 앱 안의 터미널에서 gh 에 로그인한다. 터미널이 잠잠해질 때마다 다시 읽는다.
  // 새 읽기는 도는 읽기를 버린다. 읽는 중에 온 알림은 그 읽기가 끝난 뒤 한 번으로 합친다.
  const signIn = failure?.key === key && failure.text.includes(GH_LOGIN);
  const settled = useRef(false);
  useEffect(() => {
    if (!reading && settled.current) {
      settled.current = false;
      if (signIn) return refresh();
    }
    return signIn ? whenTerminalSettles(() => { if (reading) settled.current = true; else refresh(); }) : undefined;
  }, [signIn, reading, key]);
  const ref: RefCallback<HTMLElement> = useCallback((box) => { if (box && key !== null) box.scrollTop = kept.get(key)?.top ?? 0; }, [key]);
  const onScroll = (event: UIEvent<HTMLElement>) => {
    const last = key !== null && kept.get(key);
    if (last && event.target === event.currentTarget) last.top = event.currentTarget.scrollTop;
  };
  return { value: key === null ? null : (kept.get(key)?.value as T | undefined) ?? null, failure: failure?.key === key ? failure.text : null, reading, refresh, scroll: { ref, onScroll } };
}
