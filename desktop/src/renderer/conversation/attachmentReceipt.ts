import { create } from "zustand";
import { t } from "../../shared/i18n";
import { isManifestId } from "./attachmentManifest";
import { ATTACHMENT_LIMIT, AttachmentError, type FileAttachment } from "./fileAttachment";

export type FeedbackReference = Pick<FileAttachment, "attachmentId" | "filePath" | "oldPath" | "side" |
  "startLine" | "endLine" | "sourceKind" | "snapshotId" | "repositoryId" | "worktreeId" | "feedback">;

function isFeedbackReference(value: unknown): value is FeedbackReference {
  if (!value || typeof value !== "object") return false;
  const item = value as Record<string, unknown>;
  return ["attachmentId", "filePath", "snapshotId", "repositoryId", "worktreeId", "feedback"].every(key => typeof item[key] === "string")
    && (item.oldPath === null || typeof item.oldPath === "string")
    && (item.side === "old" || item.side === "new") && Number.isSafeInteger(item.startLine) && Number.isSafeInteger(item.endLine)
    && ["head_worktree", "head_index", "index_worktree", "untracked", "worktree_file"].some(kind => item.sourceKind === kind);
}

const reviewPrefix = "akra.feedback-review.v1:";
export const feedbackReviewKey = (receiptKey: string, attachmentId: string) => `${reviewPrefix}${receiptKey}:${attachmentId}`;

type Receipt = Readonly<{
  scope: string;
  requestId: number;
  manifestIds: readonly string[];
  turnId: string | null;
  rejected?: boolean;
  feedback?: readonly FeedbackReference[];
  draftRevision?: number;
}>;
type StoredReceipt = Readonly<{ key: string; receipt: Receipt }>;

const prefix = "akra.attachment-receipt.v1:";
/** 결과를 아는 접수 기록은 최근 것만 남긴다. 초안과 저장 공간을 나누어 쓴다. */
export const SETTLED_RECEIPT_LIMIT = 200;
const readReceipts = (): readonly StoredReceipt[] => {
  if (typeof window === "undefined") return [];
  let storage: Storage;
  try {
    storage = window.localStorage;
  } catch (error) {
    if (error instanceof DOMException) return [];
    throw error;
  }
  return Object.keys(storage).filter(key => key.startsWith(prefix)).flatMap(key => {
    try {
      const value: unknown = JSON.parse(storage.getItem(key) ?? "null");
      if (!value || typeof value !== "object" || !("scope" in value) || typeof value.scope !== "string"
        || !("requestId" in value) || typeof value.requestId !== "number" || !Number.isSafeInteger(value.requestId)
        || !("manifestIds" in value) || !Array.isArray(value.manifestIds) || !value.manifestIds.length
        || value.manifestIds.length > ATTACHMENT_LIMIT.count || !value.manifestIds.every(isManifestId)
        || !("turnId" in value) || (value.turnId !== null && typeof value.turnId !== "string")) return [];
      const { scope, requestId, manifestIds, turnId } = value;
      const feedback = "feedback" in value && Array.isArray(value.feedback) &&
        value.feedback.length <= ATTACHMENT_LIMIT.count && value.feedback.every(isFeedbackReference) ? value.feedback : undefined;
      return [{ key, receipt: { scope, requestId, manifestIds, turnId, feedback, rejected: "rejected" in value && value.rejected === true,
        draftRevision: "draftRevision" in value && typeof value.draftRevision === "number" ? value.draftRevision : undefined } }];
    } catch (error) {
      if (error instanceof SyntaxError) return [];
      throw error;
    }
  }).sort((a, b) => b.key.localeCompare(a.key));
};

/** 결과를 아는 오래된 기록과 그 검토 답, 다시 보내는 대화의 거절된 기록을 지운다. 결과를 모르는 기록은 사용자가 확인할 때까지 남긴다. */
function trimReceipts(scope: string): readonly StoredReceipt[] {
  const records = readReceipts();
  const settled = records.filter(({ receipt }) => receipt.turnId !== null || receipt.rejected);
  const old = new Set([...settled.slice(SETTLED_RECEIPT_LIMIT), ...settled.filter(({ receipt }) => receipt.rejected && receipt.scope === scope)].map(({ key }) => key));
  if (old.size === 0) return records;
  for (const key of Object.keys(window.localStorage)) {
    if (old.has(key) || [...old].some(receipt => key.startsWith(feedbackReviewKey(receipt, "")))) window.localStorage.removeItem(key);
  }
  return records.filter(({ key }) => !old.has(key));
}

/** `waiting` 은 이 창이 보냈고 아직 답이 오지 않은 요청이다. 결과를 모르는 것이 아니다. */
export const useAttachmentReceipts = create<{ readonly records: readonly StoredReceipt[]; readonly waiting: ReadonlySet<string> }>(
  () => ({ records: readReceipts(), waiting: new Set() }),
);
if (typeof window !== "undefined") window.addEventListener("storage", (event) => {
  if (event.key === null || event.key.startsWith(prefix) || event.key.startsWith(reviewPrefix)) useAttachmentReceipts.setState({ records: readReceipts() });
});

/** 결과를 모르거나 거절된 요청을 사람이 확인했다. */
export function forgetReceipt(key: string): void {
  window.localStorage.removeItem(key);
  useAttachmentReceipts.setState(({ records }) => ({ records: records.filter(record => record.key !== key) }));
}

/** The durable initial state is deliberately unknown. Only a correlated RPC result can replace it. */
export function recordAttachmentRequest(batch: Readonly<{
  scope: string; files: readonly FileAttachment[]; draftRevision: number;
}>, requestId: number) {
  const { scope, draftRevision, files } = batch;
  const manifestIds = files.map(file => file.manifestId);
  if (!manifestIds.length || manifestIds.length > ATTACHMENT_LIMIT.count || !manifestIds.every(isManifestId)) {
    throw new AttachmentError(t("conversation.attachmentUnverified"));
  }
  const key = `${prefix}${Date.now()}:${crypto.randomUUID()}`;
  const feedback = files.filter(item => item.feedback.trim()).map(
    ({ attachmentId, filePath, oldPath, side, startLine, endLine, sourceKind, snapshotId, repositoryId, worktreeId, feedback }): FeedbackReference =>
      ({ attachmentId, filePath, oldPath, side, startLine, endLine, sourceKind, snapshotId, repositoryId, worktreeId, feedback }));
  const write = (turnId: string | null, rejected = false) => {
    const receipt = { scope, requestId, manifestIds, turnId, rejected, draftRevision, ...(feedback.length && { feedback }) };
    try {
      window.localStorage.setItem(key, JSON.stringify(receipt));
    } catch (error) {
      if (!(error instanceof DOMException)) throw error;
      throw new AttachmentError(turnId === null
        ? t("conversation.noSpaceNotSent")
        : t("conversation.sentNotRecorded"));
    }
    const records = useAttachmentReceipts.getState().records;
    useAttachmentReceipts.setState({ records: [{ key, receipt }, ...records.filter(record => record.key !== key)] });
  };
  const wait = (on: boolean) => useAttachmentReceipts.setState(({ waiting }) => {
    const next = new Set(waiting);
    if (on) next.add(key); else next.delete(key);
    return { waiting: next };
  });
  useAttachmentReceipts.setState({ records: trimReceipts(scope) });
  wait(true);
  const settle = (turnId: string | null, rejected = false) => { try { write(turnId, rejected); } finally { wait(false); } };
  try { write(null); } catch (error) { wait(false); throw error; }
  return { accepted: (turnId: string) => settle(turnId), rejected: () => settle(null, true), unknown: () => wait(false) };
}
