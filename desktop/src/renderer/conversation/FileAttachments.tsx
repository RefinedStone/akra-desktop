import { useEffect, useState } from "react";
import { DiffFeedbackEditor } from "./DiffFeedbackSelection";
import "./fileAttachments.css";
import { putBackLater } from "../session/undoOrder";
import { useUiStore, setFileList, toast } from "../session/uiStore";
import { type ManifestRequest, staleText } from "./attachmentSource";
import { fileMessage, lineSpan, targetKey, type DraftTarget, type FileAttachment } from "./fileAttachment";
import type { ManifestLedger } from "./attachmentManifest";
import type { ViewingLocation } from "./viewingLabel";
import { AgentFillMark } from "../agentUi/AgentFillMark";
import { Icon } from "../design/icons";
import { kindLabel } from "../work/threadDocuments";

/** Gateway 가 문서를 고르거나 뺀 이유이다. 모르는 이유는 그대로 보인다. */
const LINK_REASON: Record<string, string> = { task_link: "작업에 이어짐", path_prefix: "이 파일이나 폴더에 이어짐", repository_link: "저장소에 이어짐",
  repository_only: "저장소에만 이어짐", user_pin: "직접 고정함", user_exclude: "직접 뺌" };

/** 이 파일과 이어진 외부 문서이다 (plan 22). 문서가 없으면 말하지 않는다. */
function LinkedDocuments({ label, ledger }: { readonly label: string; readonly ledger: ManifestLedger }) {
  if (ledger.entries.length === 0) return null;
  return <details data-testid="attachment-ledger"><summary>{label} {ledger.entries.length}개{ledger.unverifiedCount > 0 && ` · 버전을 모르는 것 ${ledger.unverifiedCount}개`}</summary>
    <ul>{ledger.entries.map(entry => <li key={JSON.stringify([entry.kind, entry.key])}>
      {kindLabel(entry.kind)} {entry.key} · {entry.selected ? "씀" : "안 씀"} ({LINK_REASON[entry.reason] ?? entry.reason}){entry.observedVersion && ` · 마지막으로 본 버전 ${entry.observedVersion}`}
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
  const name = `${item.filePath}:${lineSpan(item.startLine, item.endLine)}`;
  return <div className="file-attachment-card" data-testid="file-attachment-card" data-open={open} data-agent-key={item.attachmentId}>
    <div className="file-attachment-head">
      <input type="checkbox" aria-label="포함" title="보낼 때 포함" checked={item.included} disabled={disabled} onChange={() => update({ included: !item.included })} />
      <button type="button" className="file-attachment-name" aria-expanded={open} title={open ? "접기" : "자세히 보기"} onClick={() => setOpen(!open)}>
        {name}{!item.included && <small> · 보내지 않음</small>}<Icon name={open ? "chevronDown" : "chevronRight"} size={11} />
      </button>
      <button type="button" className="chip-close" title="첨부 삭제" aria-label="첨부 삭제" disabled={disabled} onClick={remove}><Icon name="close" size={11} /></button>
    </div>
    {open && <div className="file-attachment-body">
      {item.staleReason && <p role="alert">{staleText(item.staleReason)}
        <label><input type="checkbox" disabled={disabled} checked={item.useOriginal} onChange={() => update({ useOriginal: !item.useOriginal })} />고를 때의 코드로 보내기</label></p>}
      {feedback && <><label>담은 의견<textarea disabled={disabled} value={item.feedback} data-agent-field="feedback"
        onChange={e => update({ feedback: e.target.value, draftRevision: Date.now() })} /></label>
        <AgentFillMark name={`attachments/feedback[${item.attachmentId}]`} /></>}
      <details><summary>고른 코드{feedback && (item.side === "old" ? " · 변경 전" : " · 변경 후")}</summary>
        {item.oldPath && item.oldPath !== item.filePath && <p>{item.oldPath} → {item.filePath}</p>}
        <pre>{item.before}<mark>{item.selected}</mark>{item.after}</pre></details>
      {item.manifestLedger && <LinkedDocuments label={item.currentLedger ? "고를 때 이어진 문서" : "이어진 문서"} ledger={item.manifestLedger} />}
      {item.currentLedger && <LinkedDocuments label="지금 이어진 문서" ledger={item.currentLedger} />}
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
  // plan 36 §5.3: 첨부 카드의 담은 의견 칸만 표면이다. 그 첨부의 피드백 글만 바꾸고 초안처럼 이 기기에만 남는다.
  return <section aria-label="파일 첨부" className="file-attachments" data-agent-surface="attachments" data-agent-target={key}>
    <DiffFeedbackEditor target={target} request={request} disabled={disabled} />
    {files.map((item, index) => <AttachmentCard key={item.attachmentId} files={files} index={index} disabled={disabled} change={change} remove={() => remove(item)} />)}
    {files.some(item => item.included) && <details><summary>보낼 내용 그대로 보기</summary>
      <pre data-testid="file-message-preview">{fileMessage(draft, files, viewing)}</pre></details>}
    {error && <p role="alert">{error}</p>}
  </section>;
}
