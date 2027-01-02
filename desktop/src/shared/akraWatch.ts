type Status = "external" | "reconfirm" | "healthy" | "unknown" | "changed" | "paused" | "approved" | "sent" | "review" | "merged" | "restored" | "failed" | "replaced" | "stopped";
export interface WatchCard {
  workId: string; version: number; status: Status; path: string; pointer: string;
  expected?: string | boolean | number; observed?: string | boolean | number | null;
  baseline: string; commit: string | null; checkedAt: number; repairsLeft: number; deadline: number; ready: boolean;
  kind?: "ci";
  ci?: { workflowId: string; provider: "github-actions"; baselineRun: string; baselineAttempt: number; currentRun?: string | null; currentAttempt?: number | null; readsLeft: number; until: number };
}
export type WatchRequest = {action:"list"} | {action: "register" | "recheck" | "reconfirm" | "once" | "later" | "grant" | "revoke"; workId: string; version: number; workVersion: number; path?: string; pointer?: string; workflowId?: number};
