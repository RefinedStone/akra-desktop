import { useEffect, useState } from "react";
import { DiffFeedbackEditor } from "./DiffFeedbackSelection";
import "./fileAttachments.css";
import { putBackLater } from "../session/undoOrder";
import { useUiStore, setFileList, toast } from "../session/uiStore";
import type { ManifestRequest } from "./attachmentSource";
import { fileMessage, targetKey, type DraftTarget, type FileAttachment } from "./fileAttachment";
import type { ManifestLedger } from "./attachmentManifest";
import type { ViewingLocation } from "./viewingLabel";
import { AgentFillMark } from "../agentUi/AgentFillMark";
import { Icon } from "../design/icons";

function LedgerDetails({ label, ledger }: { readonly label: string; readonly ledger: ManifestLedger }) {
  return <details data-testid="attachment-ledger"><summary>{label} · 버전 미확인 {ledger.unverifiedCount}</summary>
    <code>{ledger.id}</code>
    <p>장부에서 관측한 판입니다. 외부 최신성 또는 읽음을 확인하지 않습니다.</p>
    <ul>{ledger.entries.map(entry => <li key={JSON.stringify([entry.kind, entry.key])}>
      {entry.kind} · {entry.key} · {entry.selected ? "선택" : "제외"} ({entry.reason}) · {entry.observedVersion ?? "버전 없음"}
    </li>)}</ul>
  </details>;
}

/** 첨부 하나이다. 접으면 이름만 보인다. 피드백이 있거나 사람이 정할 것이 있으면 펴서 시작한다. */
function AttachmentCard({ files, index, disabled, change, remove }: {
  files: readonly FileAttachment[]; index: number; disabled: boolean; change(next: readonly FileAttachment[]): void; remove(): void;
}) {
  const item = files[index]!;
  const feedback = item.sourceKind !== "worktree_file" || item.diffExcerpt !== "";
  const [open, setOpen] = useState(feedback || !!item.staleReason);
  useEffect(() => {
    if (item.staleReason) setOpen(true);
  }, [item.staleReason]);
  const update = (next: Partial<FileAttachment>) => change(files.map(a => a === item ? { ...a, ...next } : a));
  const name = `${item.filePath}:${item.startLine}–${item.endLine}`;
  return <div className="file-attachment-card" data-testid="file-attachment-card" data-open={open} data-agent-key={item.attachmentId}>
    <div className="file-attachment-head">
      <input type="checkbox" aria-label="포함" title="보낼 때 포함" checked={item.included} disabled={disabled} onChange={() => update({ included: !item.included })} />
      <button type="button" className="file-attachment-name" aria-expanded={open} title={open ? "접기" : "자세히 보기"} onClick={() => setOpen(!open)}>
        {name}{!item.included && <small> · 요청에서 제외</small>}<Icon name={open ? "chevronDown" : "chevronRight"} size={11} />
      </button>
      <button type="button" className="chip-close" title="첨부 삭제" aria-label="첨부 삭제" disabled={disabled} onClick={remove}><Icon name="close" size={11} /></button>
    </div>
    {open && <div className="file-attachment-body">
      {item.staleReason && <p role="alert">{item.staleReason}
        <label><input type="checkbox" disabled={disabled} checked={item.useOriginal} onChange={() => update({ useOriginal: !item.useOriginal })} />이전 판 기준으로 보내기</label></p>}
      {feedback && <><label>피드백 수정<textarea disabled={disabled} value={item.feedback} data-agent-field="feedback"
        onChange={e => update({ feedback: e.target.value, draftRevision: Date.now() })} /></label>
        <AgentFillMark name={`attachments/feedback[${item.attachmentId}]`} /></>}
      <details><summary>{name} · {item.side === "old" ? "이전" : "이후"} · 원래 선택 보기</summary>
        <code>{item.sourceKind} · {item.oldPath ?? item.filePath} → {item.filePath}</code>
        <code>{item.origin.hostId} · {item.worktreeId} · {item.snapshotId}</code>
        <pre>{item.before}<mark>{item.selected}</mark>{item.after}</pre></details>
      {item.manifestLedger ? <LedgerDetails label="원래 선택 장부" ledger={item.manifestLedger} />
        : <small>원래 장부의 버전 확인 상태를 알 수 없음</small>}
      {item.currentLedger && <LedgerDetails label="변경된 장부" ledger={item.currentLedger} />}
      {files.length > 1 && <div className="pop-actions">{([-1, 1] as const).map(step => <button key={step} type="button" className="subtle-button"
        disabled={disabled || index + step < 0 || index + step >= files.length} onClick={() => {
          const reordered = files.filter(a => a !== item);
          reordered.splice(index + step, 0, item);
          change(reordered);
        }}>{step < 0 ? "위로" : "아래로"}</button>)}</div>}
    </div>}
  </div>;
}

/** 붙인 파일의 줄 범위이다. 입력창 안, 글 위에 보인다 (plan 47). 붙이는 칸은 `FileRangeForm` 이다. */
export function FileAttachments({ target, request, disabled, viewing = null }: {
  target: DraftTarget; request: ManifestRequest; disabled: boolean; viewing?: ViewingLocation | null;
}) {
  const [error, setError] = useState("");
  const key = targetKey(target);
  const files = useUiStore((s) => s.fileLists[key]) ?? [];
  const draft = useUiStore((s) => s.drafts[key] ?? "");
  const change = (next: readonly FileAttachment[]) => {
    try { setFileList(key, next); setError(""); } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
  };
  const remove = (item: FileAttachment) => {
    const putBack = putBackLater(files, item, (file) => file.attachmentId);
    change(files.filter(a => a !== item));
    toast(`첨부를 지웠습니다: ${item.filePath}:${item.startLine}`, () => {
      try { setFileList(key, putBack(useUiStore.getState().fileLists[key] ?? [])); }
      catch (e) { toast(`첨부를 되돌리지 못했습니다: ${e instanceof Error ? e.message : String(e)}`); }
    });
  };
  // plan 36 §5.3: 첨부 카드의 피드백 수정 칸만 표면이다. 그 첨부의 피드백 글만 바꾸고 초안처럼 이 기기에만 남는다.
  return <section aria-label="파일 첨부" className="file-attachments" data-agent-surface="attachments" data-agent-target={key}>
    <DiffFeedbackEditor target={target} request={request} disabled={disabled} />
    {files.map((item, index) => <AttachmentCard key={item.attachmentId} files={files} index={index} disabled={disabled} change={change} remove={() => remove(item)} />)}
    {files.some(item => item.included) && <details><summary>보낼 정확한 내용 미리보기</summary>
      <pre data-testid="file-message-preview">{fileMessage(draft, files, viewing)}</pre></details>}
    {error && <p role="alert">{error}</p>}
  </section>;
}
