import { t } from "../../shared/i18n";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { setDraft, setFileList, useUiStore } from "../session/uiStore";
import { currentFileTarget, reviewFiles, type ManifestRequest } from "./attachmentSource";
import { AttachmentError, fileMessage, targetKey, type DraftTarget, type FileAttachment } from "./fileAttachment";
import { recordAttachmentRequest } from "./attachmentReceipt";
import type { ViewingLocation } from "./viewingLabel";

export function attachmentBatch(target: DraftTarget, request: ManifestRequest) {
  const scope = targetKey(target);
  const state = useUiStore.getState();
  const text = state.drafts[scope] ?? "";
  const draftRevision = state.draftRevisions[scope] ?? 0;
  const textRevision = state.draftTextRevisions[scope] ?? 0;
  const files = (state.fileLists[scope] ?? []).filter(file => file.included);
  function assertScope() {
    const live = currentFileTarget();
    if (!live || targetKey(live) !== scope) throw new AttachmentError(t("conversation.movedNotSent"));
  }
  function updateFiles(update: (current: readonly FileAttachment[]) => readonly FileAttachment[]) {
    const current = useUiStore.getState().fileLists[scope] ?? [];
    const next = update(current);
    if (next.length !== current.length || next.some((file, index) => current[index] !== file)) setFileList(scope, next);
  }
  async function preflight(reserved: boolean, signal?: AbortSignal) {
    assertScope();
    if (reserved && files.some(file => targetKey(file.origin) !== scope || file.staleReason)) {
      throw new AttachmentError(t("conversation.changedNotQueued"));
    }
    const reviewed = await reviewFiles(request, files, target);
    signal?.throwIfAborted();
    assertScope();
    const live = useUiStore.getState();
    if (!files.every(file => live.fileLists[scope]?.includes(file))) {
      throw new AttachmentError(t("conversation.attachmentsChanged"));
    }
    if (reviewed.some((file, i) => file !== files[i])) {
      updateFiles(current => current.map(file => reviewed[files.indexOf(file)] ?? file));
      throw new AttachmentError(t("conversation.somethingChanged"));
    }
    if (reviewed.some(file => file.staleReason && (reserved || !file.useOriginal))) {
      throw new AttachmentError(t("conversation.chooseOldOrAgain"));
    }
  }
  function assertUnchangedDraft() {
    const live = useUiStore.getState();
    const included = (live.fileLists[scope] ?? []).filter(file => file.included);
    if ((live.draftRevisions[scope] ?? 0) !== draftRevision || included.length !== files.length ||
      included.some((file, index) => files[index] !== file)) {
      throw new AttachmentError(t("conversation.draftChanged"));
    }
  }
  function prepareSubmission(viewing: ViewingLocation | null = null) {
    let receipt: ReturnType<typeof recordAttachmentRequest> | undefined;
    return {
      wire: fileMessage(text, files, viewing),
      beforeSend(id: number) { assertScope(); receipt = recordAttachmentRequest({ scope, files, draftRevision }, id); },
      accepted(turnId: string) {
        if (!receipt) throw new AttachmentError(t("conversation.receiptUnknown"));
        receipt.accepted(turnId);
        updateFiles(current => current.filter(file => !files.includes(file)));
        const live = useUiStore.getState();
        if ((live.draftTextRevisions[scope] ?? 0) === textRevision && (live.drafts[scope] ?? "") === text && text) setDraft(scope, "");
      },
      failed(error?: unknown) {
        if (error instanceof JsonRpcError) receipt?.rejected();
        else receipt?.unknown();
      },
    };
  }
  return { scope, text, preflight, assertUnchangedDraft, prepareSubmission };
}
