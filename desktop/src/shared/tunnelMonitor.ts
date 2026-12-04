/** Host lease holder: this Desktop, another app such as the launcher, nobody yet, or delegation off. */
export type TunnelDelegation = "this_app" | "other_app" | "waiting" | "off" | "unknown";

/** Why the connection is not `connected` (`reason`), or how old the last control-plane poll is. */
export interface TunnelConnectionEvidence {
  connection: "connected" | "offline" | "unknown";
  reason?: "config_missing" | "config_invalid" | "runtime_stopped" | "runtime_unready" | "stale" | "failed";
  pollAgeSeconds?: number;
}

export interface TunnelObservation extends TunnelConnectionEvidence {
  install: "ready" | "missing" | "invalid";
  /** Login of Desktop's own ChatGPT window. `off` when delegation is off. */
  chatLogin: "ready" | "login_required" | "challenge" | "unknown" | "off";
  delegation: TunnelDelegation;
  checkedAt: string;
}

export interface TunnelImageJob {
  id: string;
  requestId: string;
  state: string;
  updatedAt: string;
  hasPreview: boolean;
}

export interface TunnelMonitorBridge {
  observe(): Promise<TunnelObservation>;
  images(): Promise<{ jobs: TunnelImageJob[]; skipped: number }>;
  preview(id: string): Promise<string>;
}
