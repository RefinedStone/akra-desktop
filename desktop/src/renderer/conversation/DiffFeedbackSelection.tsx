import { type ReactNode, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { create } from "zustand";
import type { GitDiffSnapshot } from "../../shared/bridge";
import type { GitDiffSide } from "../../shared/gitDiffContext";
import { t } from "../../shared/i18n";
import { setFileList, toast, useUiStore } from "../session/uiStore";
import { openThreadCwd, useDesktopStore } from "../session/desktopStore";
import { useShownFolder } from "../session/localConversation";
import { addToDraft, focusComposer } from "./addToDraft";
import { appendCode, quotedPath } from "./quote";
import { currentFileTarget, readManifest, type ManifestRequest } from "./attachmentSource";
import { ATTACHMENT_LIMIT, AttachmentError, captureAttachment, lineName, targetKey, type DraftTarget, type FileAttachment } from "./fileAttachment";
import { splitPhysicalLines } from "./physicalLines";
import { CONTEXT_REASON } from "./SnapshotContext";
import { AgentArmedMark } from "../agentUi/AgentArmedMark";
import { AgentFillMark } from "../agentUi/AgentFillMark";
import { useArmedAction } from "../agentUi/invoke";

type Range = { readonly side: GitDiffSide; readonly startLine: number; readonly endLine: number };
/** `view` 는 의견을 열었던 diff 이다. 같은 파일이 두 곳에 보일 수 있다. */
type Offer = { readonly view: string; readonly snapshot: GitDiffSnapshot; readonly range: Range; readonly target: DraftTarget;
  readonly turnId: string | null; readonly diffExcerpt: string };
// Only the open editor is transient. Committed feedback uses the existing scoped file draft.
// `place` 는 고른 줄 밑의 칸이다. 그 diff 가 화면에 없으면 폼은 입력창 위에 있다.
const useEditor = create<{ readonly offer: Offer | null; readonly feedback: string; readonly place: HTMLElement | null }>(() => ({ offer: null, feedback: "", place: null }));
const setPlace = (place: HTMLElement | null) => useEditor.setState({ place });

/** 열린 대화의 초안의 키이다. 로컬 Codex 대화가 아니면 null 이다. */
function useOpenDraft(): string | null {
  useUiStore(state => state.view);
  return useDesktopStore(() => {
    const target = currentFileTarget(false);
    return target && targetKey(target);
  });
}

/** 의견을 쓰는 폼이 입력창에 있다. 그때는 대화가 보여야 한다. */
export function useFeedbackOpen() {
  const offer = useEditor(state => state.place ? null : state.offer);
  const draft = useOpenDraft();
  return offer !== null && targetKey(offer.target) === draft;
}

/** 이 diff 에서 의견을 쓰고 있는 줄이다. 그 줄 밑에 `FeedbackPlace` 를 둔다. */
export function useWritingRange(view: string, snapshot: GitDiffSnapshot): Range | null {
  const draft = useOpenDraft();
  const offer = useEditor(state => state.offer);
  return offer?.view === view && offer.snapshot.snapshotId === snapshot.snapshotId && targetKey(offer.target) === draft ? offer.range : null;
}

export const FeedbackPlace = () => <div ref={setPlace} />;

/** 담았지만 아직 보내지 않은 의견이다. 고칠 때는 입력창의 카드에서 고친다. */
export function usePendingComments(snapshot: GitDiffSnapshot): readonly FileAttachment[] {
  const draft = useOpenDraft();
  const files = useUiStore(state => draft === null ? undefined : state.fileLists[draft]);
  return (files ?? []).filter(file => file.snapshotId === snapshot.snapshotId && file.filePath === snapshot.path && file.feedback.trim());
}

/** 고른 줄에 의견을 쓰는 단추이다. `children` 은 단추 옆에 둔다. */
export function DiffFeedbackAction({ view, cwd, snapshot, selection, coordinates, children }: {
  readonly view: string; readonly children?: ReactNode;
  readonly cwd: string; readonly snapshot: GitDiffSnapshot; readonly selection: Range;
  readonly coordinates: readonly { readonly hunk: boolean; readonly text: string; readonly oldLine: number | null; readonly newLine: number | null }[];
}) {
  const threadView = useUiStore(s => s.view === "thread");
  // 다른 앱이 턴을 돌리는 동안에도 의견을 모은다. 보내는 것만 막힌다.
  const blocked = useDesktopStore(s => s.connection?.phase !== "connected" ? t("conversation.commentOffline")
    : s.openThreadId === null || s.openThreadId !== s.transcript?.threadId || openThreadCwd(s) !== cwd ? t("conversation.commentFolder") : undefined);
  const own = useShownFolder();
  const button = useRef<HTMLButtonElement>(null);
  // 보이는 마지막 줄을 고르면 단추는 그 아래에 있다.
  useEffect(() => { button.current?.scrollIntoView({ block: "nearest" }); }, [selection]);
  const excerptLines = () => coordinates.flatMap(row => {
    const line = selection.side === "old" ? row.oldLine : row.newLine;
    if (row.hunk || line === null || line < selection.startLine || line > selection.endLine) return [];
    return [(row.oldLine === null ? "+" : row.newLine === null ? "-" : " ") + row.text];
  });
  const offer = () => {
    const target = currentFileTarget(), state = useDesktopStore.getState();
    if (!target || target.worktree !== cwd) return;
    const diffExcerpt = excerptLines().join("\n");
    // 줄을 다시 고르는 동안 쓰던 글은 남긴다. 다른 대화에서 쓰던 글은 옮기지 않는다.
    useEditor.setState(({ offer, feedback }) => ({ feedback: offer && targetKey(offer.target) === targetKey(target) ? feedback : "",
      offer: { view, snapshot, range: selection, target, diffExcerpt, turnId: state.transcript?.turns.at(-1)?.id ?? null } }));
  };
  const content = snapshot.contents?.[selection.side];
  const valid = content?.status === "complete" && selection.startLine >= 1 && selection.endLine <= content.lineCount &&
    selection.endLine >= selection.startLine && selection.endLine - selection.startLine < ATTACHMENT_LIMIT.lines &&
    snapshot.contentStatus !== "binary" && snapshot.contentStatus !== "truncated";
  const unreadable = valid ? undefined : t("conversation.commentLimit", { count: ATTACHMENT_LIMIT.lines });
  // Claude 대화의 초안은 파일 묶음을 받지 않는다. 위치와 고른 줄을 글로 넣는다.
  if (!threadView) return <><button type="button" className="button" disabled={!valid} title={unreadable} data-testid="diff-quote" onClick={() => {
    const lines = excerptLines(), partial = lines.length <= selection.endLine - selection.startLine;
    addToDraft((draft, text) => appendCode(`${quotedPath(own, snapshot.worktreeId ?? cwd, snapshot.path)} ${lineName(selection.startLine, selection.endLine)} (${selection.side === "old" ? t("conversation.old") : t("conversation.new")}${partial ? `, ${t("conversation.onlyDiffLines")}` : ""}):`, "diff", draft, text), lines.join("\n"));
  }}>{t("conversation.putInDraft")}</button>{children}</>;
  return <><button ref={button} type="button" className="button" data-testid="diff-comment" disabled={!valid || !!blocked} title={unreadable ?? blocked} onClick={offer}>{t("conversation.feedback")}</button>{children}</>;
}

async function readQuote(offer: Offer, request: ManifestRequest): Promise<FileAttachment> {
  const { range, snapshot, target } = offer;
  const content = snapshot.contents?.[range.side];
  if (content?.status !== "complete") throw new AttachmentError(t("conversation.codeUnreadable"));
  const first = Math.max(1, range.startLine - 1), last = Math.min(content.lineCount, range.endLine + 1);
  const [result, manifest] = await Promise.all([
    window.akra.gitDiffContext(target.worktree, { source: snapshot.source, snapshotId: snapshot.snapshotId,
      side: range.side, startLine: first, endLine: last }),
    readManifest(request, target, { path: snapshot.path }),
  ]);
  if (result.status !== "available") throw new AttachmentError(t("conversation.codeUnreadableBecause", { reason: CONTEXT_REASON[result.reason] }));
  const lines = splitPhysicalLines(result.text);
  const selected = lines.slice(range.startLine - first, range.endLine - first + 1).join("");
  return captureAttachment(snapshot, { target, turnId: offer.turnId, manifestId: manifest.manifestLedger.id,
    manifestLedger: manifest.manifestLedger, draftRevision: Date.now() },
    { ...range, selected, before: first < range.startLine ? lines[0] ?? "" : "",
      after: last > range.endLine ? lines.at(-1) ?? "" : "", partial: range.startLine > 1 || range.endLine < content.lineCount,
      diffExcerpt: offer.diffExcerpt, staleReason: result.current ? null : t("conversation.fileChangedSince") });
}

export function DiffFeedbackEditor({ target, request, disabled }: {
  readonly target: DraftTarget; readonly request: ManifestRequest; readonly disabled: boolean;
}) {
  const { offer, place } = useEditor();
  const key = targetKey(target);
  if (!offer || targetKey(offer.target) !== key) return null;
  const form = <FeedbackForm key={JSON.stringify([key, offer.snapshot.snapshotId, offer.range])} offer={offer} request={request} disabled={disabled} beside={place !== null} />;
  return place ? createPortal(form, place) : form;
}

/** `beside` 이면 고른 줄이 바로 위에 있으므로 어디의 어떤 코드인지 다시 말하지 않는다. */
function FeedbackForm({ offer, request, disabled, beside }: {
  readonly offer: Offer; readonly request: ManifestRequest; readonly disabled: boolean; readonly beside: boolean;
}) {
  const [item, setItem] = useState<FileAttachment | null>(null);
  const feedback = useEditor((state) => state.feedback);
  const setFeedback = (feedback: string) => useEditor.setState({ feedback });
  const [error, setError] = useState("");
  const form = useRef<HTMLFieldSetElement>(null), field = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    if (!item) return;
    field.current?.focus();
    if (beside) form.current?.scrollIntoView({ block: "nearest" });
  }, [item, beside]);
  const addArmed = useArmedAction("diff-feedback/add");
  const key = targetKey(offer.target);
  useEffect(() => {
    let active = true;
    setItem(null); setError("");
    void readQuote(offer, request).then(value => { if (active) setItem(value); },
      (cause: unknown) => { if (active) setError(cause instanceof Error ? cause.message : String(cause)); });
    return () => { active = false; };
  }, [offer, request]);
  const close = () => {
    const diff = form.current?.closest(".snapshot-diff");
    useEditor.setState({ offer: null, feedback: "" });
    // 그 자리에서 이어서 본다. 단추는 다음에 그린다.
    requestAnimationFrame(() => diff?.querySelector<HTMLElement>('[data-testid="diff-comment"]')?.focus({ preventScroll: true }));
  };
  const add = () => {
    const live = currentFileTarget();
    if (!item || !live || targetKey(live) !== key || disabled || useEditor.getState().offer !== offer) return;
    try {
      setFileList(key, [...(useUiStore.getState().fileLists[key] ?? []), { ...item, feedback, draftRevision: Date.now() }]);
      close();
      if (!beside) focusComposer();
      // 좁은 창에서는 변경 패널이 입력창을 덮는다. 다른 앱이 턴을 돌리는 동안에는 입력창 대신 잠금 카드가 있다.
      else if (!document.querySelector<HTMLElement>(".composer-area")?.offsetParent) toast(t("conversation.commentAdded"), focusComposer,
        useDesktopStore.getState().writerElsewhere ? t("conversation.toConversation") : t("conversation.toComposer"));
    } catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
  };
  // plan 36 §5.3: 의견은 이 폼의 상태만 바꾼다. 초안에 담기는 다음 메시지의 첨부를 바꾸므로 commit 이다.
  return <fieldset ref={form} className="diff-feedback-editor" aria-label={t("conversation.feedback")} disabled={disabled} data-agent-surface="diff-feedback"
    data-agent-target={`${offer.snapshot.snapshotId}:${offer.range.side}:${offer.range.startLine}-${offer.range.endLine}`}>
    {!beside && <><legend>{t("conversation.feedback")}</legend>
      <p>{offer.snapshot.path} · {offer.range.side === "old" ? t("conversation.old") : t("conversation.new")} {lineName(offer.range.startLine, offer.range.endLine)}</p></>}
    {!item && !error && <p role="status">{t("conversation.readingLines")}</p>}
    {item && <>{!beside && <pre data-testid="feedback-selection">{item.selected}</pre>}
      <label>{t("conversation.commentToAi")}<textarea ref={field} value={feedback} data-agent-field="instruction" onChange={e => setFeedback(e.target.value)}
        onKeyDown={event => { if (event.key === "Enter" && (event.ctrlKey || event.metaKey) && !event.nativeEvent.isComposing && feedback.trim()) { event.preventDefault(); add(); } }} /></label>
      <AgentFillMark name="diff-feedback/instruction" /></>}
    {error && <p role="alert">{error}</p>}
    <button type="button" className={`button${addArmed ? " agent-armed" : ""}`} disabled={!item || !feedback.trim()} onClick={add}
      data-agent-action="add" data-agent-class="commit">{t("conversation.addComment")}</button>
    <AgentArmedMark name="diff-feedback/add" />
    <button type="button" className="button" onClick={close}>{t("common.cancel")}</button>
  </fieldset>;
}
