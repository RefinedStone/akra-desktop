import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";

import type { TunnelDelegation } from "../shared/tunnelMonitor";

/** Same rule as akra-tunnel-core: only ESRCH means the process is gone. */
export function pidAlive(pid: number, kill: (pid: number, signal: number) => unknown = process.kill): boolean {
  try { kill(pid, 0); return true; } catch (error) { return (error as NodeJS.ErrnoException).code !== "ESRCH"; }
}

/** Latest claim generation without a `released-<n>` marker, or 0 when nobody holds the lease. */
export function openClaim(entries: string[]): number {
  const generation = entries.reduce((last, name) => {
    const match = /^claim-(\d+)$/.exec(name);
    return match ? Math.max(last, Number(match[1])) : last;
  }, 0);
  return generation && !entries.includes(`released-${generation}`) ? generation : 0;
}

export function leaseDelegation(holder: number, ownPid: number, alive: (pid: number) => boolean): TunnelDelegation {
  if (!Number.isSafeInteger(holder) || holder <= 0 || !alive(holder)) return "waiting";
  return holder === ownPid ? "this_app" : "other_app";
}

/** Reads the lease files only. It never takes the lease, so the observation has no side effects. */
export async function observeDelegation(home: string, enabled: boolean, alive = pidAlive): Promise<TunnelDelegation> {
  if (!enabled) return "off";
  const directory = join(home, "host-lease-v1");
  try {
    const generation = openClaim(await readdir(directory));
    if (!generation) return "waiting";
    return leaseDelegation(Number(await readFile(join(directory, `claim-${generation}`), "utf8")), process.pid, alive);
  } catch {
    return "waiting";
  }
}
