import { feedbackReviewKey, type FeedbackReference, useAttachmentReceipts } from "./attachmentReceipt";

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

/** 저장하지 못하면 false 이고, 의견은 전의 상태로 남는다. */
export function saveReview(receiptKey: string, item: FeedbackReference, review: Review | null): boolean {
  const key = feedbackReviewKey(receiptKey, item.attachmentId);
  try {
    if (review) window.localStorage.setItem(key, JSON.stringify(review));
    else window.localStorage.removeItem(key);
  } catch { return false; }
  // 답은 저장소에만 있다. 기록을 보는 화면이 지금 어느 대화에 있든 다시 읽게 한다.
  useAttachmentReceipts.setState(({ records }) => ({ records: [...records] }));
  return true;
}
