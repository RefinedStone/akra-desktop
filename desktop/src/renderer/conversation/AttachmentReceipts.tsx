import { useMemo, useState } from "react";
import { toast } from "../session/uiStore";
import { forgetReceipt, useAttachmentReceipts } from "./attachmentReceipt";
import type { DraftTarget } from "./fileAttachment";
import { FeedbackHistory } from "./FeedbackHistory";
import { isDone, loadReview, saveReview } from "./feedbackReview";

/**
 * 보낸 줄 의견 가운데 아직 확인하지 않은 것과, 결과를 모르거나 거절된 요청이다. 입력창 위에 있으므로 할 일이 남은 것만 보인다.
 * 요청과 턴의 ID 는 저장한 기록에 있다. `sending` 동안에는 지금 보내는 요청의 결과를 아직 모르는 것이 정상이다.
 */
export function AttachmentReceipts({ scope, target, sending }: { readonly scope: string; readonly target: DraftTarget; readonly sending: boolean }) {
  const records = useAttachmentReceipts(state => state.records);
  const [saved, setSaved] = useState(0);
  const { requests, comments } = useMemo(() => {
    const own = records.filter(({ receipt }) => receipt.scope === scope);
    return {
      // 거절된 요청은 다시 보내기 전까지만 말한다.
      requests: own.filter(({ receipt }, index) => receipt.rejected ? index === 0 : receipt.turnId === null),
      comments: own.flatMap(({ key, receipt }) => receipt.turnId === null ? [] : (receipt.feedback ?? []).map(item => ({ item, key, review: loadReview(key, item) })))
        .filter(({ review }) => !isDone(review)),
    };
  }, [records, scope, saved]);
  const save = (chosen: typeof comments, review: Parameters<typeof saveReview>[2]) => {
    for (const { key, item } of chosen) saveReview(key, item, review);
    setSaved(count => count + 1);
  };
  const finish = (chosen: typeof comments) => {
    save(chosen, { choice: "confirmed", snapshotId: null });
    toast(`의견 ${chosen.length}개를 확인했습니다.`, () => {
      for (const { key, item, review } of chosen) saveReview(key, item, review);
      setSaved(count => count + 1);
    });
  };
  return <>
    {requests.filter(({ receipt }) => receipt.rejected || !sending).map(({ key, receipt }) =>
      <p key={key} className="sent-request" role="status" data-testid="attachment-receipt" data-status={receipt.rejected ? "rejected" : "unknown"}>
        <span>{receipt.rejected ? "첨부를 보내지 못했습니다. 글과 첨부는 입력창에 있습니다."
          : "첨부가 갔는지 확인하지 못했습니다. 대화에 보이지 않으면 다시 보내세요."}</span>
        <button type="button" className="subtle-button" onClick={() => forgetReceipt(key)}>확인함</button>
      </p>)}
    {comments.length > 0 && <details className="sent-comments" data-testid="sent-comments">
      <summary>보낸 의견 · 확인할 것 {comments.length}개</summary>
      <ul>{comments.map((comment) => <FeedbackHistory key={`${comment.key}:${comment.item.attachmentId}`} item={comment.item} review={comment.review} target={target}
        onAskAgain={(snapshotId) => save([comment], { choice: "requested", snapshotId })} onDone={() => finish([comment])} />)}</ul>
      {comments.length > 1 && <button type="button" className="subtle-button" onClick={() => finish(comments)}>모두 확인함</button>}
    </details>}
  </>;
}
