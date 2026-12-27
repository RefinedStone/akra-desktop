import { afterEach, expect, it, vi } from "vitest";
import { feedbackReviewKey, recordAttachmentRequest, SETTLED_RECEIPT_LIMIT, useAttachmentReceipts } from "./attachmentReceipt";
import type { FileAttachment } from "./fileAttachment";

afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

/** 브라우저의 Storage 처럼 키만 열거된다. */
function storage(): Storage {
  const methods = {
    getItem(this: Record<string, string>, key: string) { return this[key] ?? null; },
    setItem(this: Record<string, string>, key: string, value: string) { this[key] = value; },
    removeItem(this: Record<string, string>, key: string) { delete this[key]; },
  };
  return Object.create(methods) as Storage;
}

it("drops the oldest settled receipts with their reviews and keeps every unresolved one", () => {
  vi.useFakeTimers();
  const local = storage();
  vi.stubGlobal("window", { localStorage: local });
  const record = (scope: string) => {
    vi.advanceTimersByTime(1);
    return recordAttachmentRequest({ scope, draftRevision: 1, files: [{ manifestId: "a".repeat(64), feedback: "" } as FileAttachment] }, 1);
  };
  const stored = () => Object.keys(local).filter(key => key.startsWith("akra.attachment-receipt")).map(key => (JSON.parse(local.getItem(key)!) as { scope: string }).scope);

  record("unknown");
  record("oldest").accepted("turn");
  const oldest = useAttachmentReceipts.getState().records.find(({ receipt }) => receipt.scope === "oldest")!.key;
  local.setItem(feedbackReviewKey(oldest, "item"), "{}");
  local.setItem("akra.theme", "dark");
  record("rejected").rejected();
  for (let index = 1; index < SETTLED_RECEIPT_LIMIT; index += 1) record(`kept-${index}`).accepted("turn");
  expect(stored()).toContain("oldest");

  record("newest");

  const scopes = stored();
  expect(scopes).toHaveLength(SETTLED_RECEIPT_LIMIT + 2);
  expect(scopes).not.toContain("oldest");
  expect(scopes).toEqual(expect.arrayContaining(["unknown", "rejected", "newest"]));
  expect(useAttachmentReceipts.getState().records.map(({ receipt }) => receipt.scope).sort()).toEqual([...scopes].sort());
  expect(Object.keys(local).some(key => key.startsWith("akra.feedback-review"))).toBe(false);
  expect(local.getItem("akra.theme")).toBe("dark");
});

it("waits for the answer before it calls a request unknown, and forgets a refused request that is sent again", () => {
  useAttachmentReceipts.setState({ records: [], waiting: new Set() });
  vi.stubGlobal("window", { localStorage: storage() });
  const send = () => recordAttachmentRequest({ scope: "again", draftRevision: 1, files: [{ manifestId: "a".repeat(64), feedback: "" } as FileAttachment] }, 1);
  const shown = () => useAttachmentReceipts.getState().records.map(({ key, receipt }) =>
    useAttachmentReceipts.getState().waiting.has(key) ? "waiting" : receipt.turnId ?? (receipt.rejected ? "rejected" : "unknown"));

  const refused = send();
  expect(shown()).toEqual(["waiting"]);
  refused.rejected();
  expect(shown()).toEqual(["rejected"]);
  const lost = send();
  expect(shown()).toEqual(["waiting"]);
  lost.unknown();
  expect(shown()).toEqual(["unknown"]);
  send().accepted("turn");
  expect([...shown()].sort()).toEqual(["turn", "unknown"]);

  // 기록을 갱신하지 못해도 기다리는 것으로 남지 않는다.
  const full = send();
  vi.spyOn(window.localStorage, "setItem").mockImplementation(() => { throw new DOMException("full", "QuotaExceededError"); });
  expect(() => full.accepted("late")).toThrow("다시 보내기 전에");
  expect(send).toThrow("초안은 그대로입니다");
  expect(useAttachmentReceipts.getState().waiting.size).toBe(0);
});
