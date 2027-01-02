import { useMemo } from "react";
import { t } from "../../shared/i18n";
import { toast } from "../session/uiStore";
import { forgetReceipt, useAttachmentReceipts } from "./attachmentReceipt";
import type { DraftTarget } from "./fileAttachment";
import { FeedbackHistory } from "./FeedbackHistory";
import { isDone, loadReview, saveReview } from "./feedbackReview";

/**
 * 보낸 줄 의견 가운데 아직 확인하지 않은 것과, 결과를 모르거나 거절된 요청이다. 입력창 위에 있으므로 할 일이 남은 것만 보인다.
 * 요청과 턴의 ID 는 저장한 기록에 있다. 답을 기다리는 요청의 결과를 모르는 것은 정상이므로 말하지 않는다.
 */
export function AttachmentReceipts({ scope, target }: { readonly scope: string; readonly target: DraftTarget }) {
  const { records, waiting } = useAttachmentReceipts();
  const { requests, comments } = useMemo(() => {
    const own = records.filter(({ receipt }) => receipt.scope === scope);
    return {
      requests: own.filter(({ key, receipt }) => receipt.turnId === null && !waiting.has(key)),
      comments: own.flatMap(({ key, receipt }) => receipt.turnId === null ? [] : (receipt.feedback ?? []).map(item => ({ item, key, review: loadReview(key, item) })))
        .filter(({ review }) => !isDone(review)),
    };
  }, [records, scope, waiting]);
  const finish = (chosen: typeof comments) => {
    const saved = chosen.filter(({ key, item }) => saveReview(key, item, { choice: "confirmed", snapshotId: null }));
    if (saved.length < chosen.length) toast(t("conversation.commentsNoSpace", { count: chosen.length - saved.length }));
    if (saved.length > 0) toast(t("conversation.commentsChecked", { count: saved.length }), () => {
      if (saved.filter(({ key, item, review }) => !saveReview(key, item, review)).length > 0) toast(t("conversation.commentsNotRestored"));
    });
  };
  return <>
    {requests.map(({ key, receipt }) =>
      <p key={key} className="sent-request" role="status" data-testid="attachment-receipt" data-status={receipt.rejected ? "rejected" : "unknown"}>
        <span>{receipt.rejected ? t("conversation.attachmentsNotSent")
          : t("conversation.attachmentsUnknown")}</span>
        <button type="button" className="subtle-button" onClick={() => forgetReceipt(key)}>{t("conversation.markChecked")}</button>
      </p>)}
    {comments.length > 0 && <details className="sent-comments" data-testid="sent-comments">
      <summary>{t("conversation.sentComments", { count: comments.length })}</summary>
      <ul>{comments.map((comment) => <FeedbackHistory key={`${comment.key}:${comment.item.attachmentId}`} item={comment.item} review={comment.review} target={target}
        onAskAgain={(snapshotId) => saveReview(comment.key, comment.item, { choice: "requested", snapshotId })} onDone={() => finish([comment])} />)}</ul>
      {comments.length > 1 && <button type="button" className="subtle-button" onClick={() => finish(comments)}>{t("conversation.markAllChecked")}</button>}
    </details>}
  </>;
}
