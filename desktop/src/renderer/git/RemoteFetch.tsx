// `origin` 의 브랜치는 마지막으로 가져온 때의 모습이다. 그때가 언제인지 말하고, 누르면 새로 가져온다.
import { useEffect, useRef, useState } from "react";
import { create } from "zustand";

import { relativeAge } from "../sidebar/threadStatus";

/** 폴더마다 하나이다. 다른 화면에 갔다가 돌아와도 남는다. */
const useFetches = create<Readonly<Record<string, { readonly running: boolean; readonly error: string | null } | undefined>>>(() => ({}));
export const isFetching = (cwd: string) => useFetches.getState()[cwd]?.running === true;

async function fetchRemote(cwd: string): Promise<void> {
  useFetches.setState({ [cwd]: { running: true, error: null } });
  const result = await window.akra.gitFetch(cwd).catch((cause: unknown) => ({ ok: false as const, message: cause instanceof Error ? cause.message : String(cause) }));
  useFetches.setState({ [cwd]: { running: false, error: result.ok ? null : result.message } });
}

export function RemoteFetch({ cwd, onFetched }: { cwd: string; onFetched(): void }) {
  const { running, error } = useFetches((fetches) => fetches[cwd]) ?? { running: false, error: null };
  /** 읽기 전과 `origin` 이 없는 저장소에서는 null 이다. */
  const [fetchedAt, setFetchedAt] = useState<number | "unknown" | null>(null);
  const ran = useRef(false);
  useEffect(() => {
    if (running) {
      ran.current = true;
      if (fetchedAt !== null) return;
    } else if (ran.current) {
      ran.current = false;
      // 실패한 fetch 는 git 의 기록을 비운다. 이미 보인 때는 그대로 맞다.
      if (error) return;
      onFetched();
    }
    void window.akra.gitFetchedAt(cwd).then(setFetchedAt, () => setFetchedAt(null));
  }, [cwd, running]);

  if (fetchedAt === null) return null;
  const age = fetchedAt === "unknown" ? null : relativeAge(fetchedAt, Date.now());
  return (
    <div className="remote-fetch" data-testid="remote-fetch">
      <span className="muted">{age === null ? "origin 을 언제 가져왔는지 모릅니다." : `origin 의 브랜치는 ${age === "방금" ? age : `${age} 전에`} 가져온 상태입니다.`}</span>
      <button type="button" className="button" disabled={running} onClick={() => void fetchRemote(cwd)}>{running ? "가져오는 중…" : "지금 가져오기"}</button>
      {error && <span className="error" role="alert">가져오지 못했습니다. {error}</span>}
    </div>
  );
}
