export interface TunnelObservation {
  install: "ready" | "missing" | "invalid";
  connection: "connected" | "offline" | "unknown";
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
