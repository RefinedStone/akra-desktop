import type { DesktopAgentAnswer, DesktopAgentReviewRequest } from "../../shared/desktopAgent";
import type { GitDiffSide } from "../../shared/gitDiffContext";

export interface ReviewLineControl {
  snapshotId: string;
  currentLine: number | null;
  go(side: GitDiffSide, line: number): boolean;
  /** 그 줄을 표시하고 보인다. 선택이 아니다: 원문과 피드백 단추를 열지 않는다. */
  show(side: GitDiffSide, line: number): boolean;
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
