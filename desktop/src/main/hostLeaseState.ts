import { access, readdir, readFile } from "node:fs/promises";
import { join } from "node:path";

import type { TunnelDelegation } from "../shared/tunnelMonitor";

/** Same rule as akra-tunnel-core: only ESRCH means the process is gone. */
export function pidAlive(pid: number, kill: (pid: number, signal: number) => unknown = process.kill): boolean {
  try { kill(pid, 0); return true; } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ESRCH") return false;
    throw error;
  }
}

/** Latest claim generation without a `released-<n>` marker, or 0 when nobody holds the lease. */
export function openClaim(entries: string[]): number {
  const generation = entries.reduce((last, name) => {
    const match = /^claim-(\d+)$/.exec(name);
    if (!match) return last;
    const generation = Number(match[1]);
    if (!Number.isSafeInteger(generation) || generation <= 0 || String(generation) !== match[1]) {
      throw new Error("HOST_LEASE_INVALID");
    }
    return Math.max(last, generation);
  }, 0);
  return generation && !entries.includes(`released-${generation}`) ? generation : 0;
}

export function leaseDelegation(holder: number, ownPid: unknown, alive: (pid: number) => boolean): TunnelDelegation {
  if (!Number.isSafeInteger(holder) || holder <= 0) return "unknown";
  try { if (!alive(holder)) return "waiting"; } catch { return "unknown"; }
  return holder === ownPid ? "this_app" : "other_app";
}

/** Same rule as `selectChatHome`: published jobs mean that the driver leases only Desktop's own home. */
export function chatLeaseHome(sourceHome: string, ownHome: string): Promise<string> {
  return access(join(ownHome, "chat-jobs-v1")).then(() => ownHome, () => sourceHome);
}

/**
 * Reads the lease files only. It never takes the lease, so the observation has no side effects.
 * `webHostPid` is the process that takes the lease for this app.
 */
export async function observeDelegation(home: string, enabled: boolean, webHostPid: unknown, alive = pidAlive): Promise<TunnelDelegation> {
  if (!enabled) return "off";
  const directory = join(home, "host-lease-v1");
  try {
    // Re-read the generation after checking the PID: release/claim can race.
    for (let attempt = 0; attempt < 2; attempt++) {
      let entries: string[];
      try { entries = await readdir(directory); } catch (error) {
        if ((error as NodeJS.ErrnoException).code === "ENOENT") return "waiting";
        throw error;
      }
      const generation = openClaim(entries);
      if (!generation) return "waiting";
      const holder = Number(await readFile(join(directory, "claim-" + generation), "utf8"));
      const result = leaseDelegation(holder, webHostPid, alive);
      if (openClaim(await readdir(directory)) === generation) return result;
    }
    return "unknown";
  } catch {
    return "unknown";
  }
}
