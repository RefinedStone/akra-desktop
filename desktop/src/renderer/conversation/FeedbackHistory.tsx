import { useState } from "react";
import type { GitFileDiff } from "../../shared/bridge";
import { t } from "../../shared/i18n";
import { addToDraft } from "./addToDraft";
import type { FeedbackReference } from "./attachmentReceipt";
import { currentFileTarget } from "./attachmentSource";
import { fileFromDiff } from "./diff";
import type { Review } from "./feedbackReview";
import { lineName, targetKey, type DraftTarget } from "./fileAttachment";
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
      if (!live || targetKey(live) !== targetKey(target)) throw new Error(t("conversation.commentReopen"));
    };
    assertScope();
    const source = await window.akra.gitFileDiff(target.worktree, item.filePath, false, item.sourceKind === "untracked" ? "review_untracked_origin" : item.sourceKind);
    assertScope();
    if (!source.snapshot || source.snapshot.repositoryId !== item.repositoryId || source.snapshot.worktreeId !== item.worktreeId) {
      throw new Error(t("conversation.commentOtherFolder"));
    }
    return source;
  };
  const show = () => {
    setBusy(true); setError(""); setFresh(null);
    read().then(setFresh, (cause: unknown) => setError(cause instanceof Error ? cause.message : String(cause))).finally(() => setBusy(false));
  };
  const place = `${item.filePath} ${lineName(item.startLine, item.endLine)}${item.side === "old" ? ` (${t("conversation.old")})` : ""}`;
  const askAgain = () => {
    addToDraft(appendText, `${t("conversation.draftCheckAgain", { place, quote: quoteText(item.feedback) })}\n\n`);
    onAskAgain(fresh?.snapshot?.snapshotId ?? null);
  };
  const snapshot = fresh?.snapshot;
  const view = fresh && fileFromDiff(fresh, item.filePath);
  const since = review?.snapshotId ? t("conversation.sinceAskedAgain") : t("conversation.sinceComment");
  return <li data-testid="feedback-history">
    <p>{item.feedback}</p>
    <div className="sent-comment-row">
      <span className="muted" data-testid="feedback-review-status">{place}{review && ` · ${t("conversation.askedAgain")}`}</span>
      <button type="button" className="subtle-button" disabled={busy} aria-expanded={fresh !== null} onClick={() => fresh ? setFresh(null) : show()}>{fresh ? t("conversation.hideCode") : t("conversation.showCodeNow")}</button>
      <button type="button" className="subtle-button" onClick={askAgain}>{t("conversation.askAgain")}</button>
      <button type="button" className="subtle-button" onClick={onDone}>{t("conversation.markChecked")}</button>
    </div>
    {error && <p role="alert">{error}</p>}
    {snapshot && view && <div data-testid="feedback-review-diff">
      <p className="muted">{t("conversation.fileSince", { since, result: snapshot.snapshotId === (review?.snapshotId ?? item.snapshotId) ? t("conversation.sinceUnchanged") : t("conversation.sinceChanged") })}</p>
      {view.diff && <SnapshotDiffView key={snapshot.snapshotId} cwd={target.worktree} file={view.diff} snapshot={snapshot} git={window.akra} />}
      {view.note && <p>{fresh?.kind === "gitDiff" && fresh.text === "" ? t("conversation.nothingToCompare") : view.note}</p>}
    </div>}
  </li>;
}
