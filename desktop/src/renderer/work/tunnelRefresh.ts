import type { TunnelMonitorBridge, TunnelObservation } from "../../shared/tunnelMonitor";

type Publish = (state: { phase: "loading" | "failed" } | {
  phase: "ready"; observation: TunnelObservation; account: string;
}) => void;

/** Serialize reads and coalesce focus events. Account status may acquire the host lease,
 * so observe the lease only after that request has settled. */
export function createTunnelRefresh(bridge: Pick<TunnelMonitorBridge, "observe">, readAccount: (() => Promise<string>) | undefined, publish: Publish) {
  let running = false;
  let pending = false;
  let disposed = false;
  async function drain() {
    running = true;
    publish({ phase: "loading" });
    try {
      while (pending && !disposed) {
        pending = false;
        let account = "미확인";
        try { if (readAccount) account = await readAccount(); } catch { /* Account failure does not hide other evidence. */ }
        if (disposed) return;
        try {
          const observation = await bridge.observe();
          if (!disposed && !pending) publish({ phase: "ready", observation, account });
        } catch {
          if (!disposed && !pending) publish({ phase: "failed" });
        }
      }
    } finally {
      running = false;
    }
  }
  return {
    refresh() {
      if (disposed) return;
      pending = true;
      if (!running) void drain();
    },
    dispose() { disposed = true; pending = false; },
  };
}
