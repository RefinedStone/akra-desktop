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
    if (!live || targetKey(live) !== scope) throw new AttachmentError("대상이 바뀌었습니다. 원래 대화에서 다시 검토하세요.");
  }
  function updateFiles(update: (current: readonly FileAttachment[]) => readonly FileAttachment[]) {
    const current = useUiStore.getState().fileLists[scope] ?? [];
    const next = update(current);
    if (next.length !== current.length || next.some((file, index) => current[index] !== file)) setFileList(scope, next);
  }
  async function preflight(reserved: boolean, signal?: AbortSignal) {
    assertScope();
    if (reserved && files.some(file => targetKey(file.origin) !== scope || file.staleReason)) {
      throw new AttachmentError("예약에는 현재 대상에서 확인한 새 선택만 사용할 수 있습니다.");
    }
    const reviewed = await reviewFiles(request, files, target);
    signal?.throwIfAborted();
    assertScope();
    const live = useUiStore.getState();
    if (!files.every(file => live.fileLists[scope]?.includes(file))) {
      throw new AttachmentError("선택한 첨부가 바뀌었습니다. 다시 검토하세요.");
    }
    if (reviewed.some((file, i) => file !== files[i])) {
      updateFiles(current => current.map(file => reviewed[files.indexOf(file)] ?? file));
      throw new AttachmentError("원래 선택을 보존했습니다. 변경 내용을 검토하세요.");
    }
    if (reviewed.some(file => file.staleReason && (reserved || !file.useOriginal))) {
      throw new AttachmentError("새 범위를 선택하거나 이전 판 기준 전송을 확인하세요.");
    }
  }
  function assertUnchangedDraft() {
    const live = useUiStore.getState();
    const included = (live.fileLists[scope] ?? []).filter(file => file.included);
    if ((live.draftRevisions[scope] ?? 0) !== draftRevision || included.length !== files.length ||
      included.some((file, index) => files[index] !== file)) {
      throw new AttachmentError("초안이 바뀌었습니다. 변경된 내용을 다시 검토하세요.");
    }
  }
  function prepareSubmission(viewing: ViewingLocation | null = null) {
    let receipt: ReturnType<typeof recordAttachmentRequest> | undefined;
    return {
      wire: fileMessage(text, files, viewing),
      beforeSend(id: number) { assertScope(); receipt = recordAttachmentRequest({ scope, files, draftRevision }, id); },
      accepted(turnId: string) {
        if (!receipt) throw new AttachmentError("첨부 접수 요청을 확인할 수 없습니다.");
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
