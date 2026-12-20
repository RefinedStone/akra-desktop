import { useEffect, useMemo, useState } from "react";

import type { AttentionThread } from "./threadAttention";

const PREFIX = "akra:sidebar:thread-pin:";

export function useThreadPins(endpoint: string | null, rows: readonly AttentionThread[]) {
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
      return new Set(prefix ? rows.filter(row => localStorage.getItem(prefix + row.thread.id) === "true").map(row => row.thread.id) : []);
    } catch {
      return new Set<string>();
    }
  }, [prefix, rows, revision]);

  const toggle = (id: string) => {
    if (!prefix) return false;
    try {
      const key = prefix + id;
      if (localStorage.getItem(key) === "true") localStorage.removeItem(key);
      else localStorage.setItem(key, "true");
      update(value => value + 1);
      return true;
    } catch {
      return false;
    }
  };
  return { pinned, toggle };
}
