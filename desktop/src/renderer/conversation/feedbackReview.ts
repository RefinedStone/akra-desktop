import { feedbackReviewKey, type FeedbackReference } from "./attachmentReceipt";

/** `archived` 는 전 판의 "보관"이다. 지금은 확인한 것과 같다. */
type Choice = "confirmed" | "requested" | "archived";
/** `snapshotId` 는 다시 부탁할 때 본 판이다. 보지 않고 답했으면 없다. */
export type Review = { readonly choice: Choice; readonly snapshotId: string | null };

const isChoice = (value: unknown): value is Choice => value === "confirmed" || value === "requested" || value === "archived";

export const isDone = (review: Review | null): boolean => review !== null && review.choice !== "requested";

export function loadReview(receiptKey: string, item: FeedbackReference): Review | null {
  try {
    const value: unknown = JSON.parse(window.localStorage.getItem(feedbackReviewKey(receiptKey, item.attachmentId)) ?? "null");
    return value && typeof value === "object" && "choice" in value && isChoice(value.choice)
      ? { choice: value.choice, snapshotId: "snapshotId" in value && typeof value.snapshotId === "string" ? value.snapshotId : null } : null;
  } catch { return null; }
}

export function saveReview(receiptKey: string, item: FeedbackReference, review: Review | null): void {
  const key = feedbackReviewKey(receiptKey, item.attachmentId);
  try {
    if (review) window.localStorage.setItem(key, JSON.stringify(review));
    else window.localStorage.removeItem(key);
  } catch { /* 저장하지 못하면 의견이 목록에 남는다. */ }
}
