import { useState, useSyncExternalStore } from "react";
import { t } from "../../shared/i18n";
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
    queue.remove(threadId, item.id);
    if (!item.attachment) toast(t("conversation.queueRemoved"), () => {
      if (!queue.restore(threadId, item)) toast(t("conversation.queueNotRestored", { text: item.text }));
    });
  };
  return <section className="queued-inputs" aria-label={t("conversation.queue")} data-testid="queued-inputs">
    <div><strong>{t("conversation.queueCount", { count: visible.length })}</strong> <span className="muted">{visible.some(item => item.attachment) ? t("conversation.queueClosesFiles") : t("conversation.queueCloses")}</span></div>
    {(scopedNotice || (state.paused && visible.length > 0)) && <p role="status">{scopedNotice ?? state.paused}
      {state.paused && !!visible.length && <button type="button" className="button" onClick={() => run(resume)} disabled={state.items.some((item) => item.state !== "queued")}>{t("conversation.queueContinue")}</button>}</p>}
    {error && <p className="error">{error}</p>}
    <ol>{visible.map((item, index) => <li key={item.id}>
      {item.editing !== undefined ? <>
        <textarea aria-label={t("conversation.queueEdit")} value={item.editing} onChange={(event) => queue.setEditing(threadId, item.id, event.target.value)} />
        <button type="button" className="button" onClick={() => run(() => queue.edit(threadId, item.id, item.editing ?? ""))}>{t("conversation.saveEdit")}</button>
        <button type="button" className="button" onClick={() => queue.setEditing(threadId, item.id, null)}>{t("common.cancel")}</button>
        <span className="muted">{t("conversation.editingNotSent")}</span>
      </> : <><span className="queued-input-text" title={item.text}>{item.text}</span>
        {item.images.length > 0 && <span className="muted">{t("conversation.imageCount", { count: item.images.length })}</span>}
        {item.attachment && <span className="muted">{t("conversation.withReviewed")}</span>}
        {item.state !== "queued" && <span className="muted">{item.state === "sending" ? t("conversation.confirming") : t("conversation.resultUnknown")}</span>}
        {!item.attachment && <button type="button" className="icon-button" title={t("conversation.edit")} aria-label={t("conversation.edit")} disabled={item.state !== "queued"} onClick={() => queue.setEditing(threadId, item.id, item.text)}><Icon name="pencil" size={14} /></button>}
        {visible.length > 1 && <>
          <button type="button" className="icon-button" title={t("conversation.up")} aria-label={t("conversation.queueUp", { number: index + 1 })} disabled={item.state !== "queued" || index === 0} onClick={() => queue.move(threadId, item.id, -1)}>↑</button>
          <button type="button" className="icon-button" title={t("conversation.down")} aria-label={t("conversation.queueDown", { number: index + 1 })} disabled={item.state !== "queued" || index === visible.length - 1} onClick={() => queue.move(threadId, item.id, 1)}>↓</button>
        </>}
        {item.state === "unknown" && !item.attachment && rewrite && <button type="button" className="button" title={t("conversation.queueReuseHint")}
          onClick={() => { if (rewrite(item.text, item.images)) queue.remove(threadId, item.id); }}>{t("conversation.reuse")}</button>}
        {item.state === "unknown"
          ? <button type="button" className="button" onClick={() => queue.remove(threadId, item.id)}>{t("conversation.queueCheckRemove")}</button>
          : <button type="button" className="icon-button" title={item.attachment ? t("conversation.queueCancel") : t("common.delete")} aria-label={item.attachment ? t("conversation.queueCancel") : t("common.delete")} disabled={item.state === "sending"} onClick={() => remove(item)}><Icon name="close" size={14} /></button>}
      </>}
    </li>)}</ol>
  </section>;
}
