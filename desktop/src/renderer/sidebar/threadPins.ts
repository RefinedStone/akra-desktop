import { useEffect, useMemo, useRef, useState } from "react";

import { GATEWAY_OFFLINE } from "../rpc/jsonRpcClient";
import { PINNED_SECTION } from "../session/desktopStore";

const PREFIX = "akra:sidebar:thread-pin:";

/**
 * 고정한 대화이다. Codex 대화는 서버의 고정 묶음을 쓴다: Codex 앱의 고정과 같다. 서버가 묶음을 모르는 대화는 이 PC 에 적는다.
 * `pin` 은 서버에 적는 길이다. 없으면 이 PC 에만 적는다. 있으면 전에 이 PC 에 적은 고정을 서버로 한 번 옮긴다. 사람이 만든 다른 묶음에
 * 있는 대화는 옮기지 않는다: 대화는 묶음 하나에만 있을 수 있어서, 옮기면 그 묶음에서 나온다. 그 고정은 이 PC 에 남는다.
 */
export function useThreadPins(endpoint: string | null, rows: readonly { thread: { id: string; section?: string | null } }[], pin?: (id: string, pinned: boolean) => Promise<void>) {
  const [revision, update] = useState(0);
  const prefix = endpoint ? PREFIX + JSON.stringify(endpoint) + ":" : null;
  useEffect(() => {
    const sync = (event: StorageEvent) => {
      if (prefix && (event.key === null || event.key.startsWith(prefix))) update(value => value + 1);
    };
    window.addEventListener("storage", sync);
    return () => window.removeEventListener("storage", sync);
  }, [prefix]);

  const pinned = useMemo(() => {
    try {
      return new Set(prefix ? rows.filter(row => row.thread.section === PINNED_SECTION || localStorage.getItem(prefix + row.thread.id) === "true").map(row => row.thread.id) : []);
    } catch {
      return new Set(rows.filter(row => row.thread.section === PINNED_SECTION).map(row => row.thread.id));
    }
  }, [prefix, rows, revision]);

  const moved = useRef(new Set<string>());
  useEffect(() => {
    if (!prefix || !pin) return;
    for (const { thread: { id, section } } of rows) {
      if ((section !== null && section !== PINNED_SECTION) || !pinned.has(id) || moved.current.has(id)) continue;
      try { if (localStorage.getItem(prefix + id) !== "true") continue; } catch { return; }
      // 옮기지 못하면 이 PC 의 고정이 남고, 다음에 켤 때 다시 옮긴다.
      moved.current.add(id);
      void (section ? Promise.resolve() : pin(id, true)).then(() => { localStorage.removeItem(prefix + id); update(value => value + 1); }).catch(() => undefined);
    }
  }, [prefix, rows, pinned, pin]);

  /** 바꾸지 못하면 던진다. */
  const toggle = async (id: string) => {
    if (!prefix) throw new Error(GATEWAY_OFFLINE);
    const section = rows.find((row) => row.thread.id === id)?.thread.section;
    const key = prefix + id, next = !pinned.has(id), onServer = pin && section !== undefined;
    // 이 PC 에만 있던 고정을 풀 때 서버의 다른 묶음은 그대로 둔다.
    if (onServer && (next || section === PINNED_SECTION)) await pin(id, next);
    if (!next || onServer) localStorage.removeItem(key);
    else localStorage.setItem(key, "true");
    update(value => value + 1);
  };
  return { pinned, toggle };
}
