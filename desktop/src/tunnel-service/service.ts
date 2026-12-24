import { createHash } from "node:crypto";
import { realpath } from "node:fs/promises";
import { join, resolve } from "node:path";
import { acquireHostLease } from "akra-tunnel-core/chat";
import { resolveTunnelClientState } from "akra-tunnel-core/tunnel";
import { ManagedTunnelBundle } from "../main/managedTunnelBundle";
import { ManagedTunnelControl } from "../main/managedTunnelControl";
import type { TunnelControlRequest, TunnelControlResult, TunnelManagementStatus } from "../shared/tunnelMonitor";

type Selection = { home: string; receipt: string; runtimeStore: string };

export interface TunnelUserService {
  readonly watching: boolean;
  control(request: TunnelControlRequest): Promise<TunnelControlResult>;
  status(): Promise<TunnelManagementStatus>;
  close(): Promise<void>;
}

async function canonicalPath(path: string): Promise<string> {
  return realpath(path).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return resolve(path);
    throw error;
  });
}

const powerEvents = [
  ["lock-screen", "locked", true], ["unlock-screen", "locked", false],
  ["suspend", "suspended", true], ["resume", "suspended", false],
] as const;

type PowerEvent = (typeof powerEvents)[number][0];
interface TunnelPowerSource {
  on(event: PowerEvent, listener: () => void): void;
  off(event: PowerEvent, listener: () => void): void;
  getSystemIdleState(seconds: number): string;
}

/** The supervisor holds the profile lease for the duration of the OS-event subscription. */
export async function openTunnelUserService(
  selection: Selection, power: TunnelPowerSource,
): Promise<TunnelUserService> {
  // Keep the verified bundle and the state path relative to that worker's directory for this service lifetime.
  const bundle = await new ManagedTunnelBundle(selection.receipt, selection.runtimeStore).installed();
  if (bundle?.desktopControlVersion !== 1 || bundle.desktopManagedOwnershipVersion !== 1) {
    return { watching: false, status: async () => ({ status: "unavailable" }), control: async () => ({ status: "unavailable" }), close: async () => {} };
  }

  const home = await canonicalPath(selection.home);
  const selected = resolveTunnelClientState(home).directory;
  const directory = selected === undefined ? undefined : await canonicalPath(resolve(bundle.manager, selected));
  const stateKey = process.platform === "win32" ? directory?.toLowerCase() : directory;
  const profile = createHash("sha256").update(JSON.stringify(stateKey ?? null)).digest("hex");
  const lease = await acquireHostLease(join(home, "akra-tunnel-supervisor", profile));
  if (!lease) {
    return { watching: false, status: async () => ({ status: "busy" }), control: async () => ({ status: "busy" }), close: async () => {} };
  }

  const control = new ManagedTunnelControl(async () => bundle, () => home,
    () => power.getSystemIdleState(1) === "locked");
  const listeners = powerEvents.map(([event, reason, active]) => {
    const listener = () => control.setPowerHold(reason, active);
    power.on(event, listener);
    return { event, listener };
  });
  control.watch();
  return {
    watching: true,
    control: request => control.control(request),
    status: () => control.status(),
    close: async () => {
      for (const { event, listener } of listeners) power.off(event, listener);
      control.dispose();
      await lease.release();
    },
  };
}
