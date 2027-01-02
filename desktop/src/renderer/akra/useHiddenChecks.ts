import { useEffect, useState } from "react";

// Store only opaque question identities. Never save prompts or project names.
const key = "akra.hiddenTechnicalChecks.v1";
function read(): string[] {
  try {
    const items: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
    return Array.isArray(items) ? items.filter(id => typeof id === "string").slice(-1000) : [];
  } catch { return []; }
}

export function useHiddenChecks() {
  const [ids, setIds] = useState(read);
  useEffect(() => {
    const sync = (event: StorageEvent) => {
      if (event.key === key || event.key === null) setIds(read());
    };
    window.addEventListener("storage", sync);
    return () => window.removeEventListener("storage", sync);
  }, []);
  function change(items: string[], hide: boolean) {
    const next = new Set(ids);
    for (const id of items) {
      if (hide) next.add(id);
      else next.delete(id);
    }
    const saved = [...next].slice(-1000);
    try { localStorage.setItem(key, JSON.stringify(saved)); }
    catch { /* Storage disabled. Keep the selection in this window. */ }
    setIds(saved);
  }
  return { ids: new Set(ids), change };
}
