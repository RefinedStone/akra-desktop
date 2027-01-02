import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { feedbackReviewKey, type FeedbackReference } from "./attachmentReceipt";
import { isDone, loadReview, saveReview } from "./feedbackReview";

const item: FeedbackReference = { attachmentId: "note", filePath: "a.ts", oldPath: null, side: "new", startLine: 1, endLine: 1,
  sourceKind: "head_worktree", snapshotId: "s", repositoryId: "r", worktreeId: "w", feedback: "고치세요" };
const stored = new Map<string, string>();
beforeEach(() => vi.stubGlobal("window", { localStorage: {
  getItem: (key: string) => stored.get(key) ?? null, setItem: (key: string, value: string) => stored.set(key, value), removeItem: (key: string) => stored.delete(key),
} }));
afterEach(() => { stored.clear(); vi.unstubAllGlobals(); });

it("keeps a comment until the user is done with it, and reads the answers of the version before", () => {
  const read = (value: string | null) => {
    if (value !== null) stored.set(feedbackReviewKey("receipt", "note"), value);
    return loadReview("receipt", item);
  };
  expect(isDone(read(null))).toBe(false);
  for (const choice of ["confirmed", "archived"]) expect(isDone(read(JSON.stringify({ choice, snapshotId: "s" }))), choice).toBe(true);
  expect(isDone(read('{"choice":"requested","snapshotId":"s"}'))).toBe(false);
  for (const broken of ["{", "{}", '{"choice":"other"}']) expect(read(broken), broken).toBeNull();

  saveReview("receipt", item, { choice: "confirmed", snapshotId: null });
  expect(loadReview("receipt", item)).toEqual({ choice: "confirmed", snapshotId: null });
  expect(saveReview("receipt", item, null)).toBe(true);
  expect(stored.size).toBe(0);

  vi.spyOn(window.localStorage, "setItem").mockImplementation(() => { throw new Error("full"); });
  expect(saveReview("receipt", item, { choice: "confirmed", snapshotId: null })).toBe(false);
  expect(loadReview("receipt", item)).toBeNull();
});
