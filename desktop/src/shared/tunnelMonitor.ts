/** Host lease holder: this Desktop, another app such as the launcher, nobody yet, or delegation off. */
export type TunnelDelegation = "this_app" | "other_app" | "waiting" | "off";

export interface TunnelObservation {
  install: "ready" | "missing" | "invalid";
  connection: "connected" | "offline" | "unknown";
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
