import { useEffect, useState } from "react";
import { KERNEL_METHOD, type FleetAttention } from "./protocol";
import type { GatewayRequest } from "../work/notionHub";

/** 값이 없으면 아직 읽지 않았고, null 이면 커널이 답하지 않았다. */
type Reads = ReadonlyMap<string, FleetAttention | null>;

// A serial sweep bounds work on the shared Gateway connection. Its results never change the
// foreground attachment. A new folder set, refresh or disconnect invalidates the old sweep.
// Rows from the old sweep stay until the new one answers for that folder, so the list does not blink.
export function useFleetAttention(paths: readonly string[], request: GatewayRequest, connected: boolean, refresh: number): { reads: Reads; reading: boolean } {
  const key = JSON.stringify(paths);
  const [reads, setReads] = useState<Reads>(new Map());
  const [done, setDone] = useState<string | null>(null);
  const sweep = JSON.stringify([key, refresh]);
  useEffect(() => {
    let current = true;
    setDone(null);
    if (!connected) { setReads(new Map()); return; }
    const read = async () => {
      for (const workspace of JSON.parse(key) as string[]) {
        let result: FleetAttention | null = null;
        try {
          const snapshot = await request<FleetAttention>(KERNEL_METHOD.fleet_attention, {workspace});
          if (snapshot && typeof snapshot.kernel === "string" && snapshot.kernel && Array.isArray(snapshot.items)) result = snapshot;
        } catch { /* A stopped kernel or an old Gateway cannot confirm an empty list. */ }
        if (!current) return;
        setReads((before) => new Map(before).set(workspace, result));
      }
      if (current) setDone(sweep);
    };
    void read();
    return () => { current = false; };
  }, [key, request, connected, sweep]);
  return { reads, reading: connected && done !== sweep };
}
