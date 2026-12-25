// 원격 브랜치는 마지막으로 가져온 때의 모습이다. 그때가 언제인지 말하고, 누르면 새로 가져온다.
import { useEffect, useState } from "react";

import { relativeAge } from "../sidebar/threadStatus";

export function RemoteFetch({ cwd, onFetched }: { cwd: string; onFetched(): void }) {
  /** 읽기 전과 `origin` 이 없는 저장소에서는 null 이다. */
  const [fetchedAt, setFetchedAt] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const read = () => window.akra.gitFetchedAt(cwd).then(setFetchedAt, () => setFetchedAt(null));
  useEffect(() => { void read(); }, [cwd]);

  const run = async () => {
    setBusy(true);
    setError(null);
    const result = await window.akra.gitFetch(cwd).catch((cause: unknown) => ({ ok: false as const, message: cause instanceof Error ? cause.message : String(cause) }));
    if (result.ok) {
      await read();
      onFetched();
    } else {
      setError(result.message);
    }
    setBusy(false);
  };

  if (fetchedAt === null) return null;
  const age = relativeAge(fetchedAt, Date.now());
  return (
    <div className="remote-fetch" data-testid="remote-fetch">
      <span className="muted">원격 브랜치는 {age === "방금" ? age : `${age} 전에`} 가져온 상태입니다.</span>
      <button type="button" className="button" disabled={busy} onClick={() => void run()}>{busy ? "가져오는 중…" : "지금 가져오기"}</button>
      {error && <span className="error" role="alert">가져오지 못했습니다. {error}</span>}
    </div>
  );
}
