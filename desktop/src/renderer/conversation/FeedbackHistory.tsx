import { useState } from "react";
import type { GitFileDiff } from "../../shared/bridge";
import { currentFileTarget } from "./attachmentSource";
import type { FeedbackReference } from "./attachmentReceipt";
import { targetKey, type DraftTarget } from "./fileAttachment";
import { SnapshotDiffView } from "./SnapshotDiffView";
import { fileFromDiff } from "./WorkingTreeFile";

type Choice = "confirmed" | "requested" | "archived";
type Review = { snapshotId: string; choice: Choice };
const choices: Record<Choice, string> = { confirmed: "사용자 확인 완료", requested: "재요청하기로 기록", archived: "보관함" };
const isChoice = (value: unknown): value is Choice => value === "confirmed" || value === "requested" || value === "archived";

function loadReview(key: string): Review | null {
  try {
    const value: unknown = JSON.parse(window.localStorage.getItem(key) ?? "null");
    return value && typeof value === "object" && "choice" in value && isChoice(value.choice)
      && "snapshotId" in value && typeof value.snapshotId === "string" ? { choice: value.choice, snapshotId: value.snapshotId } : null;
  } catch { return null; }
}

export function FeedbackHistory({ item, receiptKey, target }: {
  item: FeedbackReference; receiptKey: string; target: DraftTarget;
}) {
  const key = `akra.feedback-review.v1:${receiptKey}:${item.attachmentId}`;
  const [review, setReview] = useState(() => loadReview(key));
  const [fresh, setFresh] = useState<GitFileDiff | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  async function observe() {
    const assertScope = () => {
      const live = currentFileTarget();
      if (!live || targetKey(live) !== targetKey(target)) throw new Error("원래 대화와 작업 트리에서 새 diff를 여세요.");
    };
    assertScope();
    const comparison = item.sourceKind === "untracked" ? "review_untracked_origin" : item.sourceKind;
    const source = await window.akra.gitFileDiff(target.worktree, item.filePath, false, comparison);
    assertScope();
    if (!source.snapshot || source.snapshot.repositoryId !== item.repositoryId || source.snapshot.worktreeId !== item.worktreeId) {
      throw new Error("원래 저장소와 작업 트리를 확인하지 못했습니다.");
    }
    return source;
  }
  const open = async (choice?: Choice) => {
    setBusy(true); setError("");
    if (!choice) setFresh(null);
    try {
      const source = await observe();
      setFresh(source);
      if (!choice) return;
      const snapshotId = source.snapshot?.snapshotId;
      if (!snapshotId || fresh?.snapshot?.snapshotId !== snapshotId) {
        throw new Error("검토 중에 diff가 바뀌었습니다. 새 diff를 다시 확인하세요.");
      }
      const next = { choice, snapshotId };
      window.localStorage.setItem(key, JSON.stringify(next));
      setReview(next);
    } catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
    finally { setBusy(false); }
  };
  const snapshot = fresh?.snapshot;
  const view = fresh && fileFromDiff(fresh, item.filePath);
  const changed = snapshot && snapshot.snapshotId !== item.snapshotId;
  const status = review
    ? review.choice !== "archived" && snapshot && snapshot.snapshotId !== review.snapshotId ? "새 변경으로 재검토 필요" : choices[review.choice]
    : changed ? "새 변경으로 재검토 필요" : "미확인";
  return <section data-testid="feedback-history">
    <p><code>{item.oldPath && item.oldPath !== item.filePath ? `${item.oldPath} → ` : ""}{item.filePath}:{item.startLine}–{item.endLine}</code>
      {" · "}{item.side === "old" ? "이전" : "이후"} · {item.feedback}</p>
    <p data-testid="feedback-review-status">반영 검토: {status}</p>
    <button type="button" disabled={busy} onClick={() => void open()}>같은 작업 트리의 새 diff 열기</button>
    {error && <p role="alert">{error}</p>}
    {snapshot && view && <div data-testid="feedback-review-diff">
      {snapshot.source === "worktree_file" && <p>현재 파일 원문입니다. 커밋 diff가 아닙니다.</p>}
      <p>{changed ? "원래 선택과 현재 snapshot이 다릅니다." : "원래 선택과 같은 snapshot입니다."}
        {" "}변경 또는 줄의 소실은 모델 읽음이나 반영의 증거가 아닙니다. 이전 줄은 자동으로 옮기지 않습니다.</p>
      {view.diff && <SnapshotDiffView key={snapshot.snapshotId} cwd={target.worktree} file={view.diff} snapshot={snapshot} git={window.akra} />}
      {view.note && <p>{fresh?.kind === "gitDiff" && fresh.text === "" ? "현재 비교 기준에서 변경이 없습니다." : view.note}</p>}
      <button type="button" disabled={busy} onClick={() => void open("confirmed")}>반영 확인</button>
      <button type="button" disabled={busy} onClick={() => void open("requested")}>재요청</button>
      <button type="button" disabled={busy} onClick={() => void open("archived")}>보관</button>
      {review?.choice === "requested" && <p>새 범위를 선택해 ‘AI에게 피드백’을 여세요. 재요청 선택만으로 전송하지 않습니다.</p>}
    </div>}
  </section>;
}
