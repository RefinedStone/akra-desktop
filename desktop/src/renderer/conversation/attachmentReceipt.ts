import { create } from "zustand";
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
    && ["head_worktree", "head_index", "index_worktree", "untracked"].some(kind => item.sourceKind === kind);
}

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

export const useAttachmentReceipts = create<{ readonly records: readonly StoredReceipt[] }>(
  () => ({ records: readReceipts() }),
);
if (typeof window !== "undefined") window.addEventListener("storage", (event) => {
  if (event.key === null || event.key.startsWith(prefix)) useAttachmentReceipts.setState({ records: readReceipts() });
});

/** The durable initial state is deliberately unknown. Only a correlated RPC result can replace it. */
export function recordAttachmentRequest(batch: Readonly<{
  scope: string; files: readonly FileAttachment[]; draftRevision: number;
}>, requestId: number) {
  const { scope, draftRevision, files } = batch;
  const manifestIds = files.map(file => file.manifestId);
  if (!manifestIds.length || manifestIds.length > ATTACHMENT_LIMIT.count || !manifestIds.every(isManifestId)) {
    throw new AttachmentError("첨부의 manifest ID를 확인할 수 없어 전송하지 않았습니다.");
  }
  const key = `${prefix}${Date.now()}:${crypto.randomUUID()}`;
  const feedback = files.filter(item => item.sourceKind !== "worktree_file" && item.feedback.trim()).map(
    ({ attachmentId, filePath, oldPath, side, startLine, endLine, sourceKind, snapshotId, repositoryId, worktreeId, feedback }): FeedbackReference =>
      ({ attachmentId, filePath, oldPath, side, startLine, endLine, sourceKind, snapshotId, repositoryId, worktreeId, feedback }));
  const write = (turnId: string | null, rejected = false) => {
    const receipt = { scope, requestId, manifestIds, turnId, rejected, draftRevision, ...(feedback.length && { feedback }) };
    try {
      window.localStorage.setItem(key, JSON.stringify(receipt));
    } catch (error) {
      if (!(error instanceof DOMException)) throw error;
      throw new AttachmentError(turnId === null
        ? "첨부 접수 기록을 저장할 수 없어 전송하지 않았습니다. 초안을 보존했습니다."
        : "턴이 접수됐지만 로컬 기록을 갱신하지 못했습니다. 다시 보내기 전에 대화 기록을 확인하세요.");
    }
    const records = useAttachmentReceipts.getState().records;
    useAttachmentReceipts.setState({ records: [{ key, receipt }, ...records.filter(record => record.key !== key)] });
  };
  write(null);
  return { accepted: (turnId: string) => write(turnId), rejected: () => write(null, true) };
}
