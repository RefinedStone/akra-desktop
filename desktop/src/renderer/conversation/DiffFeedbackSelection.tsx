import { useEffect, useState } from "react";
import { create } from "zustand";
import type { GitDiffSnapshot } from "../../shared/bridge";
import type { GitDiffSide } from "../../shared/gitDiffContext";
import { setFileList, useUiStore } from "../session/uiStore";
import { openThreadCwd, useDesktopStore } from "../session/desktopStore";
import { useShownFolder } from "../session/localConversation";
import { addToDraft, focusComposer } from "./addToDraft";
import { appendCode, quotedPath } from "./quote";
import { currentFileTarget, readManifest, type ManifestRequest } from "./attachmentSource";
import { ATTACHMENT_LIMIT, AttachmentError, captureAttachment, targetKey, type DraftTarget, type FileAttachment } from "./fileAttachment";
import { splitPhysicalLines } from "./physicalLines";
import { AgentArmedMark } from "../agentUi/AgentArmedMark";
import { AgentFillMark } from "../agentUi/AgentFillMark";
import { useArmedAction } from "../agentUi/invoke";

type Range = { readonly side: GitDiffSide; readonly startLine: number; readonly endLine: number };
type Offer = { readonly snapshot: GitDiffSnapshot; readonly range: Range; readonly target: DraftTarget;
  readonly turnId: string | null; readonly diffExcerpt: string };
// Only the open editor is transient. Committed feedback uses the existing scoped file draft.
const useEditor = create<{ readonly offer: Offer | null; readonly feedback: string }>(() => ({ offer: null, feedback: "" }));

export function useFeedbackOpen() {
  const offer = useEditor(state => state.offer);
  const target = currentFileTarget(false);
  return Boolean(offer && target && targetKey(offer.target) === targetKey(target));
}

export function DiffFeedbackAction({ cwd, snapshot, selection, coordinates }: {
  readonly cwd: string; readonly snapshot: GitDiffSnapshot; readonly selection: Range;
  readonly coordinates: readonly { readonly hunk: boolean; readonly text: string; readonly oldLine: number | null; readonly newLine: number | null }[];
}) {
  const threadView = useUiStore(s => s.view === "thread");
  const writable = useDesktopStore(s => s.connection?.phase === "connected" && !s.writerElsewhere &&
    s.openThreadId !== null && s.openThreadId === s.transcript?.threadId && openThreadCwd(s) === cwd);
  const own = useShownFolder();
  const excerptLines = () => coordinates.flatMap(row => {
    const line = selection.side === "old" ? row.oldLine : row.newLine;
    if (row.hunk || line === null || line < selection.startLine || line > selection.endLine) return [];
    return [(row.oldLine === null ? "+" : row.newLine === null ? "-" : " ") + row.text];
  });
  const offer = () => {
    const target = currentFileTarget(), state = useDesktopStore.getState();
    if (!target || target.worktree !== cwd || state.writerElsewhere) return;
    const diffExcerpt = excerptLines().join("\n");
    // 줄을 다시 고르는 동안 쓰던 글은 남긴다. 다른 대화에서 쓰던 글은 옮기지 않는다.
    useEditor.setState(({ offer, feedback }) => ({ feedback: offer && targetKey(offer.target) === targetKey(target) ? feedback : "",
      offer: { snapshot, range: selection, target, diffExcerpt, turnId: state.transcript?.turns.at(-1)?.id ?? null } }));
  };
  const content = snapshot.contents?.[selection.side];
  const valid = content?.status === "complete" && selection.startLine >= 1 && selection.endLine <= content.lineCount &&
    selection.endLine >= selection.startLine && selection.endLine - selection.startLine < ATTACHMENT_LIMIT.lines &&
    snapshot.contentStatus !== "binary" && snapshot.contentStatus !== "truncated";
  // Claude 대화의 초안은 파일 묶음을 받지 않는다. 위치와 고른 줄을 글로 넣는다.
  if (!threadView) return <button type="button" className="button" disabled={!valid} data-testid="diff-quote" onClick={() => {
    const lines = excerptLines(), partial = lines.length <= selection.endLine - selection.startLine;
    addToDraft((draft, text) => appendCode(`${quotedPath(own, snapshot.worktreeId ?? cwd, snapshot.path)} ${selection.startLine}–${selection.endLine}번째 줄 (변경 ${selection.side === "old" ? "전" : "후"}${partial ? ", diff 에 있는 줄만" : ""}):`, "diff", draft, text), lines.join("\n"));
  }}>초안에 넣기</button>;
  return <button type="button" className="button" disabled={!valid || !writable} onClick={offer}>AI에게 피드백</button>;
}

async function readQuote(offer: Offer, request: ManifestRequest): Promise<FileAttachment> {
  const { range, snapshot, target } = offer;
  const content = snapshot.contents?.[range.side];
  if (content?.status !== "complete") throw new AttachmentError("선택한 면의 원문을 확인할 수 없습니다.");
  const first = Math.max(1, range.startLine - 1), last = Math.min(content.lineCount, range.endLine + 1);
  const [result, manifest] = await Promise.all([
    window.akra.gitDiffContext(target.worktree, { source: snapshot.source, snapshotId: snapshot.snapshotId,
      side: range.side, startLine: first, endLine: last }),
    readManifest(request, target, { path: snapshot.path }),
  ]);
  if (result.status !== "available") throw new AttachmentError(`원래 범위를 읽을 수 없습니다: ${result.reason}`);
  const lines = splitPhysicalLines(result.text);
  const selected = lines.slice(range.startLine - first, range.endLine - first + 1).join("");
  return captureAttachment(snapshot, { target, turnId: offer.turnId, manifestId: manifest.manifestLedger.id,
    manifestLedger: manifest.manifestLedger, draftRevision: Date.now() },
    { ...range, selected, before: first < range.startLine ? lines[0] ?? "" : "",
      after: last > range.endLine ? lines.at(-1) ?? "" : "", partial: range.startLine > 1 || range.endLine < content.lineCount,
      diffExcerpt: offer.diffExcerpt, staleReason: result.current ? null : "선택 후 원본 변경" });
}

export function DiffFeedbackEditor({ target, request, disabled }: {
  readonly target: DraftTarget; readonly request: ManifestRequest; readonly disabled: boolean;
}) {
  const offer = useEditor(s => s.offer);
  const key = targetKey(target);
  if (!offer || targetKey(offer.target) !== key) return null;
  return <FeedbackForm key={JSON.stringify([key, offer.snapshot.snapshotId, offer.range])} offer={offer} request={request} disabled={disabled} />;
}

function FeedbackForm({ offer, request, disabled }: {
  readonly offer: Offer; readonly request: ManifestRequest; readonly disabled: boolean;
}) {
  const [item, setItem] = useState<FileAttachment | null>(null);
  const feedback = useEditor((state) => state.feedback);
  const setFeedback = (feedback: string) => useEditor.setState({ feedback });
  const [error, setError] = useState("");
  const addArmed = useArmedAction("diff-feedback/add");
  const key = targetKey(offer.target);
  useEffect(() => {
    let active = true;
    setItem(null); setError("");
    void readQuote(offer, request).then(value => { if (active) setItem(value); },
      (cause: unknown) => { if (active) setError(cause instanceof Error ? cause.message : String(cause)); });
    return () => { active = false; };
  }, [offer, request]);
  const close = () => useEditor.setState({ offer: null, feedback: "" });
  const add = () => {
    const live = currentFileTarget();
    if (!item || !live || targetKey(live) !== key || disabled || useEditor.getState().offer !== offer) return;
    try {
      setFileList(key, [...(useUiStore.getState().fileLists[key] ?? []), { ...item, feedback, draftRevision: Date.now() }]);
      close();
      focusComposer();
    } catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
  };
  // plan 36 §5.3: 수정 지시는 이 폼의 상태만 바꾼다. 지시에 담기는 다음 메시지의 첨부를 바꾸므로 commit 이다.
  return <fieldset className="diff-feedback-editor" disabled={disabled} data-agent-surface="diff-feedback"
    data-agent-target={`${offer.snapshot.snapshotId}:${offer.range.side}:${offer.range.startLine}-${offer.range.endLine}`}><legend>AI에게 피드백</legend>
    <p>{offer.snapshot.path} · {offer.range.side === "old" ? "이전" : "이후"} {offer.range.startLine}–{offer.range.endLine}</p>
    {!item && !error && <p role="status">원래 코드 읽는 중…</p>}
    {item && <><pre data-testid="feedback-selection">{item.selected}</pre>
      <label>수정 지시<textarea autoFocus value={feedback} data-agent-field="instruction" onChange={e => setFeedback(e.target.value)} /></label>
      <AgentFillMark name="diff-feedback/instruction" /></>}
    {error && <p role="alert">{error}</p>}
    <button type="button" className={addArmed ? "agent-armed" : undefined} disabled={!item || !feedback.trim()} onClick={add}
      data-agent-action="add" data-agent-class="commit">지시에 담기</button>
    <AgentArmedMark name="diff-feedback/add" />
    <button type="button" onClick={close}>피드백 취소</button>
  </fieldset>;
}
