import { useMemo } from "react";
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
    if (saved.length < chosen.length) toast(`의견 ${chosen.length - saved.length}개는 저장 공간이 모자라 목록에 남았습니다.`);
    if (saved.length > 0) toast(`의견 ${saved.length}개를 확인했습니다.`, () => {
      if (saved.filter(({ key, item, review }) => !saveReview(key, item, review)).length > 0) toast("저장 공간이 모자라 모두 되돌리지 못했습니다.");
    });
  };
  return <>
    {requests.map(({ key, receipt }) =>
      <p key={key} className="sent-request" role="status" data-testid="attachment-receipt" data-status={receipt.rejected ? "rejected" : "unknown"}>
        <span>{receipt.rejected ? "첨부를 보내지 못했습니다. 글과 첨부는 입력창에 있습니다."
          : "첨부가 갔는지 확인하지 못했습니다. 대화에 보이지 않으면 다시 보내세요."}</span>
        <button type="button" className="subtle-button" onClick={() => forgetReceipt(key)}>확인함</button>
      </p>)}
    {comments.length > 0 && <details className="sent-comments" data-testid="sent-comments">
      <summary>보낸 의견 · 확인할 것 {comments.length}개</summary>
      <ul>{comments.map((comment) => <FeedbackHistory key={`${comment.key}:${comment.item.attachmentId}`} item={comment.item} review={comment.review} target={target}
        onAskAgain={(snapshotId) => saveReview(comment.key, comment.item, { choice: "requested", snapshotId })} onDone={() => finish([comment])} />)}</ul>
      {comments.length > 1 && <button type="button" className="subtle-button" onClick={() => finish(comments)}>모두 확인함</button>}
    </details>}
  </>;
}
