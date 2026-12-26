import { useState, useSyncExternalStore } from "react";
import { Icon } from "../design/icons";
import type { NextTurnQueue, QueuedInput } from "../session/nextTurnQueue";
import { toast } from "../session/uiStore";

export function QueuedInputs({ queue, threadId, scope, resume, rewrite }: { queue: NextTurnQueue; threadId: string; scope: string; resume: () => void;
  rewrite?: ((text: string, images: readonly string[]) => boolean) | undefined }) {
  const state = useSyncExternalStore(queue.subscribe, () => queue.snapshot(threadId));
  const [error, setError] = useState<string | null>(null);
  const visible = state.items.filter(item => !item.attachment || item.attachment.scope === scope);
  const scopedNotice = state.attachmentNotice?.scope === scope ? state.attachmentNotice.message : null;
  if (!visible.length && !scopedNotice) return null;
  const run = (action: () => void) => {
    setError(null);
    try { action(); } catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
  };
  /** 파일을 붙인 예약은 초안이 남으므로 되돌릴 것이 없다. */
  const remove = (item: QueuedInput) => {
    const index = state.items.indexOf(item);
    queue.remove(threadId, item.id);
    if (!item.attachment) toast("예약한 글을 지웠습니다.", () => {
      if (!queue.restore(threadId, item, index)) toast(`연결이 바뀌어 되돌리지 못했습니다. 지운 글: ${item.text}`);
    });
  };
  return <section className="queued-inputs" aria-label="다음 턴 예약" data-testid="queued-inputs">
    <div><strong>다음 턴 예약 {visible.length}</strong> <span className="muted">이 창을 닫으면 지워집니다.{visible.some(item => item.attachment) && " 파일을 붙인 초안은 남습니다."}</span></div>
    {(scopedNotice || (state.paused && visible.length > 0)) && <p role="status">{scopedNotice ?? state.paused}
      {state.paused && !!visible.length && <button type="button" className="button" onClick={() => run(resume)} disabled={state.items.some((item) => item.state !== "queued")}>예약 계속</button>}</p>}
    {error && <p className="error">{error}</p>}
    <ol>{visible.map((item, index) => <li key={item.id}>
      {item.editing !== undefined ? <>
        <textarea aria-label="예약 입력 수정" value={item.editing} onChange={(event) => queue.setEditing(threadId, item.id, event.target.value)} />
        <button type="button" className="button" onClick={() => run(() => queue.edit(threadId, item.id, item.editing ?? ""))}>수정 저장</button>
        <button type="button" className="button" onClick={() => queue.setEditing(threadId, item.id, null)}>취소</button>
        <span className="muted">수정하는 동안 보내지 않습니다.</span>
      </> : <><span className="queued-input-text" title={item.text}>{item.text}</span>
        {item.images.length > 0 && <span className="muted">이미지 {item.images.length}개</span>}
        {item.attachment && <span className="muted">검토한 첨부 포함</span>}
        {item.state !== "queued" && <span className="muted">{item.state === "sending" ? "접수 확인 중" : "결과 불명"}</span>}
        {!item.attachment && <button type="button" className="icon-button" title="수정" aria-label="수정" disabled={item.state !== "queued"} onClick={() => queue.setEditing(threadId, item.id, item.text)}><Icon name="pencil" size={14} /></button>}
        {visible.length > 1 && <>
          <button type="button" className="icon-button" title="위로" aria-label={`${index + 1}번 예약 위로`} disabled={item.state !== "queued" || index === 0} onClick={() => queue.move(threadId, item.id, -1)}>↑</button>
          <button type="button" className="icon-button" title="아래로" aria-label={`${index + 1}번 예약 아래로`} disabled={item.state !== "queued" || index === visible.length - 1} onClick={() => queue.move(threadId, item.id, 1)}>↓</button>
        </>}
        {item.state === "unknown" && !item.attachment && rewrite && <button type="button" className="button" title="대화 기록에 없으면 입력창에 다시 넣고 목록에서 지웁니다. 보내지는 않습니다."
          onClick={() => { if (rewrite(item.text, item.images)) queue.remove(threadId, item.id); }}>입력 다시 쓰기</button>}
        {item.state === "unknown"
          ? <button type="button" className="button" onClick={() => queue.remove(threadId, item.id)}>기록 확인 후 목록에서 지우기</button>
          : <button type="button" className="icon-button" title={item.attachment ? "예약 취소 (초안 유지)" : "삭제"} aria-label={item.attachment ? "예약 취소 (초안 유지)" : "삭제"} disabled={item.state === "sending"} onClick={() => remove(item)}><Icon name="close" size={14} /></button>}
      </>}
    </li>)}</ol>
  </section>;
}
