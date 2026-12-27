import { useState } from "react";
import type { GitFileDiff } from "../../shared/bridge";
import { addToDraft } from "./addToDraft";
import type { FeedbackReference } from "./attachmentReceipt";
import { currentFileTarget } from "./attachmentSource";
import { fileFromDiff } from "./diff";
import type { Review } from "./feedbackReview";
import { targetKey, type DraftTarget } from "./fileAttachment";
import { appendText, quoteText } from "./quote";
import { SnapshotDiffView } from "./SnapshotDiffView";

/** 보낸 줄 의견 하나이다. 고쳤는지는 사람이 본다: 줄이 바뀌거나 없어진 것은 의견대로 고쳤다는 뜻이 아니다. */
export function FeedbackHistory({ item, review, target, onAskAgain, onDone }: {
  readonly item: FeedbackReference; readonly review: Review | null; readonly target: DraftTarget;
  onAskAgain(snapshotId: string | null): void; onDone(): void;
}) {
  const [fresh, setFresh] = useState<GitFileDiff | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const read = async () => {
    const assertScope = () => {
      const live = currentFileTarget();
      if (!live || targetKey(live) !== targetKey(target)) throw new Error("의견을 보낸 대화를 다시 여세요.");
    };
    assertScope();
    const source = await window.akra.gitFileDiff(target.worktree, item.filePath, false, item.sourceKind === "untracked" ? "review_untracked_origin" : item.sourceKind);
    assertScope();
    if (!source.snapshot || source.snapshot.repositoryId !== item.repositoryId || source.snapshot.worktreeId !== item.worktreeId) {
      throw new Error("이 의견은 다른 작업 폴더의 파일에 쓴 것입니다.");
    }
    return source;
  };
  const show = () => {
    setBusy(true); setError(""); setFresh(null);
    read().then(setFresh, (cause: unknown) => setError(cause instanceof Error ? cause.message : String(cause))).finally(() => setBusy(false));
  };
  const place = `${item.filePath} ${item.startLine === item.endLine ? item.startLine : `${item.startLine}–${item.endLine}`}번째 줄${item.side === "old" ? " (변경 전)" : ""}`;
  const askAgain = () => {
    addToDraft(appendText, `앞에 보낸 의견을 다시 확인해 주세요. ${place}:\n${quoteText(item.feedback)}\n\n`);
    onAskAgain(fresh?.snapshot?.snapshotId ?? null);
  };
  const snapshot = fresh?.snapshot;
  const view = fresh && fileFromDiff(fresh, item.filePath);
  const since = review?.snapshotId ? "다시 부탁한" : "의견을 보낸";
  return <li data-testid="feedback-history">
    <p>{item.feedback}</p>
    <div className="sent-comment-row">
      <span className="muted" data-testid="feedback-review-status">{place}{review && " · 다시 부탁함"}</span>
      <button type="button" className="subtle-button" disabled={busy} aria-expanded={fresh !== null} onClick={() => fresh ? setFresh(null) : show()}>{fresh ? "코드 접기" : "지금 코드 보기"}</button>
      <button type="button" className="subtle-button" onClick={askAgain}>다시 부탁하기</button>
      <button type="button" className="subtle-button" onClick={onDone}>확인함</button>
    </div>
    {error && <p role="alert">{error}</p>}
    {snapshot && view && <div data-testid="feedback-review-diff">
      <p className="muted">{since} 뒤에 이 파일이 {snapshot.snapshotId === (review?.snapshotId ?? item.snapshotId) ? "바뀌지 않았습니다." : "바뀌었습니다. 의견대로 고쳤는지 확인하세요."}</p>
      {view.diff && <SnapshotDiffView key={snapshot.snapshotId} cwd={target.worktree} file={view.diff} snapshot={snapshot} git={window.akra} />}
      {view.note && <p>{fresh?.kind === "gitDiff" && fresh.text === "" ? "커밋했거나 되돌려서, 지금은 비교할 변경이 없습니다." : view.note}</p>}
    </div>}
  </li>;
}
