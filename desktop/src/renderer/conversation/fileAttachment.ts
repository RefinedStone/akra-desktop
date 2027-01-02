import type { GitDiffSnapshot, GitDiffSource, GitFileDiff } from "../../shared/bridge";
import { t } from "../../shared/i18n";
import { isManifestLedger, type ManifestLedger } from "./attachmentManifest";
import { splitPhysicalLines } from "./physicalLines";
import { appendCode, appendText } from "./quote";
import { isViewingLocation, type ViewingLocation } from "./viewingLabel";

export const ATTACHMENT_LIMIT = { count: 8, lines: 100, bytes: 16_384, totalLines: 300, totalBytes: 49_152 } as const;
export type DraftTarget = { readonly hostId: string; readonly worktree: string; readonly threadId: string };
type Selection = { readonly startLine: number; readonly endLine: number };
export type FileAttachment = Readonly<Selection & {
  schemaVersion: 1; attachmentId: string; createdAt: string; draftRevision: number;
  origin: DraftTarget; turnId: string | null; repositoryId: string; worktreeId: string;
  sourceKind: GitDiffSource; snapshotId: string; filePath: string; oldPath: string | null;
  headOid: string | null; manifestId: string; side: "old" | "new"; fingerprint: string;
  selected: string; before: string; after: string; diffExcerpt: string; feedback: string;
  partial: boolean; truncated: boolean; included: boolean; staleReason: string | null; useOriginal: boolean;
  manifestLedger?: ManifestLedger;
  currentLedger?: ManifestLedger;
}>;

/** 글에 적는 줄이다: `3번째 줄`, `3–5번째 줄`. */
export function lineName(start: number, end: number): string {
  return start === end ? t("conversation.line", { line: start }) : t("conversation.lines", { line: lineSpan(start, end) });
}

/** "3" 이나 "3–8" 이다. */
export function lineSpan(start: number, end: number): string {
  return start === end ? String(start) : `${start}–${end}`;
}

export function targetKey(target: DraftTarget): string {
  return JSON.stringify(["file-draft-v1", target.hostId, target.worktree, target.threadId]);
}
const bytes = (value: string) => new TextEncoder().encode(value).length;
export class AttachmentError extends Error {}
const reduceSelection = t("conversation.attachmentsOver");

type CaptureOrigin = Readonly<{ target: DraftTarget; turnId: string | null; manifestId: string; draftRevision: number; manifestLedger?: ManifestLedger }>;

export async function captureSelection(diff: GitFileDiff, range: Selection, origin: CaptureOrigin): Promise<FileAttachment> {
  const snapshot = diff.snapshot;
  if (snapshot?.source !== "worktree_file" ||
      snapshot.contentStatus !== "complete" || diff.kind !== "content" || diff.truncated || diff.text.includes("\uFFFD")) {
    throw new AttachmentError(t("conversation.rangeWholeFile"));
  }
  // Keep original CRLF and the presence/absence of the final newline.
  const lines = splitPhysicalLines(diff.text);
  const { startLine, endLine } = range;
  if (!Number.isSafeInteger(startLine) || !Number.isSafeInteger(endLine) || startLine < 1 || endLine < startLine || endLine > lines.length) {
    throw new AttachmentError(t("conversation.rangeReal", { last: lines.length }));
  }
  if (endLine - startLine + 1 > ATTACHMENT_LIMIT.lines) throw new AttachmentError(reduceSelection);
  const selected = lines.slice(startLine - 1, endLine).join("");
  const before = lines[startLine - 2] ?? "", after = lines[endLine] ?? "";
  return captureAttachment(snapshot, origin, { ...range, selected, before, after, side: "new", diffExcerpt: "",
    partial: startLine > 1 || endLine < lines.length, staleReason: null });
}

export async function captureAttachment(snapshot: GitDiffSnapshot, origin: CaptureOrigin, quote: Pick<FileAttachment,
  "side" | "startLine" | "endLine" | "before" | "selected" | "after" | "diffExcerpt" | "partial" | "staleReason">): Promise<FileAttachment> {
  if (!snapshot.repositoryId || !snapshot.worktreeId) throw new AttachmentError(t("conversation.repositoryUnknown"));
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(quote.selected));
  const attachment: FileAttachment = {
    schemaVersion: 1, attachmentId: crypto.randomUUID(), createdAt: new Date().toISOString(), draftRevision: origin.draftRevision,
    origin: origin.target, turnId: origin.turnId, repositoryId: snapshot.repositoryId, worktreeId: snapshot.worktreeId,
    sourceKind: snapshot.source, snapshotId: snapshot.snapshotId, filePath: snapshot.path, oldPath: snapshot.originalPath,
    headOid: snapshot.headOid, manifestId: origin.manifestId, ...quote,
    fingerprint: Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join(""),
    feedback: "", truncated: false, included: true, useOriginal: false,
    ...(origin.manifestLedger && { manifestLedger: origin.manifestLedger }),
  };
  checkBundle([attachment]);
  return attachment;
}

export function checkBundle(items: readonly FileAttachment[]): void {
  let totalBytes = 0, totalLines = 0;
  for (const item of items.filter((entry) => entry.included)) {
    const content = item.before + item.selected + item.after + item.diffExcerpt + item.feedback;
    const size = bytes(content);
    const lines = (content.match(/\n/g)?.length ?? 0) + (content.endsWith("\n") ? 0 : 1);
    if (size > ATTACHMENT_LIMIT.bytes || item.endLine - item.startLine + 1 > ATTACHMENT_LIMIT.lines) throw new AttachmentError(reduceSelection);
    totalBytes += size; totalLines += lines;
  }
  if (items.length > ATTACHMENT_LIMIT.count || totalBytes > ATTACHMENT_LIMIT.totalBytes || totalLines > ATTACHMENT_LIMIT.totalLines) {
    throw new AttachmentError(reduceSelection);
  }
}

/** JSON values, never interpolated fence delimiters. The preview is the wire text. `viewing` is the composer's "보는 중" chip (#3165). */
export function fileMessage(instruction: string, items: readonly FileAttachment[], viewing: ViewingLocation | null = null): string {
  const quotedContext = items.filter(item => item.included).map(item => ({
    filePath: item.filePath, sourceKind: item.sourceKind, side: item.side,
    startLine: item.startLine, endLine: item.endLine, before: item.before, selected: item.selected, after: item.after,
    diffExcerpt: item.diffExcerpt, feedback: item.feedback, partial: item.partial, useOriginal: item.useOriginal,
    ...(/^[a-f0-9]{64}$/.test(item.manifestId) ? { manifestId: item.manifestId } : {}),
  }));
  if (!quotedContext.length && !viewing) return instruction;
  return JSON.stringify({ instruction, ...(quotedContext.length ? { quotedContext } : {}), ...(viewing ? { viewing } : {}) }, null, 2);
}

/** 다른 앱에 붙여 넣을 글이다. 줄 의견은 자리, 고른 코드, 의견의 차례로 적는다. 고른 뒤에 바뀐 코드이면 그렇게 적는다: 글에는 확인하는 칸이 없다. */
export function handoffText(draft: string, files: readonly FileAttachment[]): string {
  return files.filter(({ included }) => included).reduce((text, file) => {
    const notes = [file.sourceKind !== "worktree_file" && (file.side === "old" ? t("conversation.old") : t("conversation.new")), file.staleReason && t("conversation.codeChangedSince")].filter(Boolean).join(", ");
    return appendText(appendCode(`${file.filePath} ${lineName(file.startLine, file.endLine)}${notes && ` (${notes})`}`, "", text, file.selected), file.feedback.trim());
  }, draft).trim();
}

const object = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null;
const optionalText = (value: unknown) => value === null || typeof value === "string";

export type QuotedFile = Pick<FileAttachment, "filePath" | "startLine" | "endLine" | "feedback">;
const quotedFile = (item: unknown): item is QuotedFile => object(item)
  && ["filePath", "sourceKind", "side", "before", "selected", "after", "diffExcerpt", "feedback"].every((key) => typeof item[key] === "string")
  && ["startLine", "endLine"].every((key) => Number.isSafeInteger(item[key]))
  && ["partial", "useOriginal"].every((key) => typeof item[key] === "boolean");

/** `fileMessage` 가 쓴 글이면 나눈다. 모양이 조금이라도 다르면 사람이 쓴 JSON 으로 보고 null 을 준다: 그때는 원문을 보인다. */
export function parseFileMessage(text: string): { instruction: string; quotedContext: readonly QuotedFile[]; viewing: ViewingLocation | null } | null {
  if (!text.startsWith('{\n  "instruction": ')) return null;
  let parsed: unknown;
  try { parsed = JSON.parse(text); } catch { return null; }
  if (!object(parsed) || JSON.stringify(parsed, null, 2) !== text) return null;
  const { instruction, quotedContext, viewing, ...rest } = parsed;
  if (typeof instruction !== "string" || Object.keys(rest).length > 0 || (quotedContext === undefined && viewing === undefined)) return null;
  if (quotedContext !== undefined && !(Array.isArray(quotedContext) && quotedContext.length > 0 && quotedContext.every(quotedFile))) return null;
  if (viewing !== undefined && !isViewingLocation(viewing)) return null;
  return { instruction, quotedContext: quotedContext ?? [], viewing: viewing ?? null };
}

export function isFileAttachment(item: unknown): item is FileAttachment {
  return object(item) && item.schemaVersion === 1 && Number.isSafeInteger(item.draftRevision)
    && ["attachmentId", "createdAt", "repositoryId", "worktreeId", "snapshotId", "filePath", "manifestId", "fingerprint",
      "selected", "before", "after", "diffExcerpt", "feedback"].every((key) => typeof item[key] === "string")
    && object(item.origin) && typeof item.origin.hostId === "string" && typeof item.origin.threadId === "string" && typeof item.origin.worktree === "string"
    && (item.side === "new" || item.side === "old")
    && ["head_worktree", "head_index", "index_worktree", "untracked", "worktree_file"].some((kind) => kind === item.sourceKind)
    && typeof item.startLine === "number" && Number.isSafeInteger(item.startLine) && item.startLine > 0
    && typeof item.endLine === "number" && Number.isSafeInteger(item.endLine) && item.endLine >= item.startLine
    && [item.turnId, item.oldPath, item.headOid, item.staleReason].every(optionalText)
    && (item.manifestLedger === undefined || (isManifestLedger(item.manifestLedger) && item.manifestLedger.id === item.manifestId))
    && (item.currentLedger === undefined || isManifestLedger(item.currentLedger))
    && ["partial", "truncated", "included", "useOriginal"].every((key) => typeof item[key] === "boolean");
}
