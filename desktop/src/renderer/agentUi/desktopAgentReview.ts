import type { DesktopAgentAnswer, DesktopAgentReviewRequest } from "../../shared/desktopAgent";
import type { GitDiffSide } from "../../shared/gitDiffContext";

export interface ReviewLineControl {
  snapshotId: string;
  currentLine: number | null;
  go(side: GitDiffSide, line: number): boolean;
}

type ReviewNavigation = (request: DesktopAgentReviewRequest) => DesktopAgentAnswer;
let mounted: ReviewNavigation | undefined;

export function registerReviewNavigation(navigate: ReviewNavigation): () => void {
  mounted = navigate;
  return () => {
    if (mounted === navigate) mounted = undefined;
  };
}

export function navigateDesktopReview(request: DesktopAgentReviewRequest): DesktopAgentAnswer {
  return mounted?.(request) ?? { status: "stale" };
}
