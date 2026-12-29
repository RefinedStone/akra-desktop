import { type ReactNode, useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { SelectedLineRange } from "@pierre/diffs";
import type { AkraBridge, GitDiffSnapshot } from "../../shared/bridge";
import type { GitDiffSide } from "../../shared/gitDiffContext";
import { t } from "../../shared/i18n";
import type { ReviewLineControl } from "../agentUi/desktopAgentReview";
import type { DiffFile } from "./diff";
import { Icon } from "../design/icons";
import { diffCoordinates, selectionAt, type DiffCoordinate, type DiffSelection } from "./diffCoordinates";
import { DiffBody, type DiffLineNote, selectablePatch } from "./DiffView";
import { CONTEXT_REASON, SnapshotContext } from "./SnapshotContext";
import { DiffFeedbackAction, FeedbackPlace, usePendingComments, useWritingRange } from "./DiffFeedbackSelection";
import "./snapshotDiff.css";

/** `@pierre/diffs` 가 diff 를 그리는 요소이다. 줄은 그 shadow root 에 있다. */
const DIFF_ELEMENT = "diffs-container";

/** 변경 패널의 파일이다. 조작을 파일의 머리와 메뉴로 옮긴다 (plan 49). 다른 화면은 이 값을 주지 않고 조작을 모두 diff 위에 둔다. */
export interface FileDiffTools {
  /** 파일의 머리에서 이전/다음 변경 단추를 그릴 칸이다. */
  readonly stepper: HTMLElement | null;
  /** 찾기와 줄 범위의 줄을 보인다. */
  readonly shown: boolean;
  readonly wrap: boolean;
}

/** #2827 consumes source/side/file coordinates through onSelectionChange. This surface never sends a message. */
export function SnapshotDiffView({ cwd, file, snapshot, git, selection: controlledSelection, onSelectionChange, onLineControl, tools }: {
  readonly cwd: string; readonly file: DiffFile; readonly snapshot: GitDiffSnapshot;
  readonly git: Pick<AkraBridge, "gitDiffContext">;
  readonly selection?: DiffSelection | null;
  readonly onSelectionChange?: (selection: DiffSelection | null) => void;
  readonly onLineControl?: (control: ReviewLineControl | null) => void;
  readonly tools?: FileDiffTools;
}) {
  const [picked, setSelection] = useState<DiffSelection | null>(null);
  // 같은 내용을 다시 읽으면 스냅샷만 바뀐다. 고른 줄은 그대로 맞다.
  const localSelection = useMemo(() => picked && selectionAt(snapshot, { side: picked.side, startLine: picked.startLine, endLine: picked.endLine }), [picked, snapshot]);
  const selection = controlledSelection === undefined ? localSelection : controlledSelection;
  const [side, setSide] = useState<GitDiffSide>(file.kind === "delete" ? "old" : "new");
  const [start, setStart] = useState<number | "">(1);
  const [end, setEnd] = useState<number | "">(1);
  const [query, setQuery] = useState("");
  const [matchIndex, setMatchIndex] = useState(-1);
  const [hunkIndex, setHunkIndex] = useState(-1);
  /** 이전/다음 변경으로 간 줄이다. 선택이 아니다: 원문과 피드백 단추를 열지 않는다. */
  const [mark, setMark] = useState<SelectedLineRange | null>(null);
  /** diff 엔진은 우리가 넣은 줄도 사람이 고른 것처럼 알린다. 같은 객체이면 무시한다. */
  const given = useRef<SelectedLineRange | null>(null);
  const root = useRef<HTMLElement>(null);
  const [ownWrap, setWrap] = useState(false);
  const wrap = tools?.wrap ?? ownWrap;
  const [whitespace, setWhitespace] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [revealSelection, setRevealSelection] = useState(false);
  useEffect(() => {
    if (controlledSelection === undefined) return;
    setSide(controlledSelection?.side ?? "new");
    setStart(controlledSelection?.startLine ?? 1);
    setEnd(controlledSelection?.endLine ?? 1);
  }, [controlledSelection]);
  const coordinates = useMemo(() => diffCoordinates(file), [file]);
  const hunks = useMemo(() => coordinates.filter((row) => row.hunk), [coordinates]);
  const matches = useMemo(() => query.trim() ? coordinates.filter((row) => !row.hunk &&
    (side === "old" ? row.oldLine : row.newLine) !== null && row.text.toLocaleLowerCase().includes(query.toLocaleLowerCase())) : [], [coordinates, query, side]);
  const choose = useCallback((value: DiffSelection | null, reveal = true) => {
    if (value) {
      const info = snapshot.contents?.[value.side];
      if (info?.status !== "complete" || value.startLine < 1 || value.endLine > info.lineCount ||
        value.endLine - value.startLine >= 200) {
        setNotice(t("conversation.lineNotChoosable"));
        return;
      }
    }
    setMark(null); setSelection(value); setRevealSelection(reveal); onSelectionChange?.(value); setNotice(null);
    if (value) { setSide(value.side); setStart(value.startLine); setEnd(value.endLine); }
  }, [snapshot, onSelectionChange]);
  useLayoutEffect(() => {
    if (!onLineControl) return;
    const go: ReviewLineControl["go"] = (side, line) => {
      const info = snapshot.contents?.[side];
      if (info?.status !== "complete" || line < 1 || line > info.lineCount) return false;
      const target = selectionAt(snapshot, { side, startLine: line, endLine: line });
      if (!target) return false;
      choose(target);
      return true;
    };
    onLineControl({
      snapshotId: snapshot.snapshotId,
      currentLine: selection?.startLine ?? null,
      go,
      show(side, line) {
        // 줄을 그대로 그린 표시에는 찾아갈 줄 번호가 없고, 큰 diff 는 뒤가 잘려 있다. 그때는 원문으로 보인다.
        const drawn = selectablePatch(file) !== null && coordinates.some((row) => !row.hunk && (side === "old" ? row.oldLine : row.newLine) === line);
        if (!drawn) return go(side, line);
        choose(null, false);
        setMark({ side: side === "old" ? "deletions" : "additions", start: line, end: line });
        return true;
      },
    });
    return () => onLineControl(null);
  }, [choose, coordinates, file, onLineControl, selection, snapshot]);
  const visit = (row: DiffCoordinate | undefined) => {
    if (!row) return;
    const preferred = side === "old" ? row.oldLine : row.newLine;
    const line = preferred ?? row.newLine ?? row.oldLine;
    if (line === null) return;
    const targetSide = preferred !== null ? side : row.newLine !== null ? "new" : "old";
    choose(selectionAt(snapshot, { side: targetSide, startLine: line, endLine: line }));
  };
  const move = (kind: "hunk" | "match", delta: number) => {
    const rows = kind === "hunk" ? hunks : matches;
    if (rows.length === 0) return;
    const previous = kind === "hunk" ? hunkIndex : matchIndex;
    const index = previous < 0 ? (delta > 0 ? 0 : rows.length - 1) : (previous + delta + rows.length) % rows.length;
    if (kind === "hunk") setHunkIndex(index); else setMatchIndex(index);
    visit(rows[index]);
  };
  const stepHunk = (delta: number) => {
    const index = (Math.max(hunkIndex, 0) + delta + hunks.length) % hunks.length;
    setHunkIndex(index);
    const head = hunks[index]!;
    // 줄을 그대로 그린 표시에는 찾아갈 줄 번호가 없다. 그때는 원문으로 보인다.
    if (!root.current?.querySelector(DIFF_ELEMENT)) return visit(head);
    const changed = coordinates.slice(coordinates.indexOf(head) + 1).find((row) => row.oldLine === null || row.newLine === null) ?? head;
    const line = changed.newLine ?? changed.oldLine;
    if (line === null) return;
    choose(null, false);
    setMark({ side: changed.newLine === null ? "deletions" : "additions", start: line, end: line });
  };
  useEffect(() => {
    if (!mark) return;
    // 막 펼친 파일의 diff 는 몇 프레임 뒤에 그려진다.
    let tries = 60, frame = 0;
    const reveal = () => {
      const line = root.current?.querySelector(DIFF_ELEMENT)?.shadowRoot?.querySelector("[data-selected-line]");
      if (line) line.scrollIntoView({ block: "center" });
      else if ((tries -= 1) > 0) frame = requestAnimationFrame(reveal);
    };
    reveal();
    return () => cancelAnimationFrame(frame);
  }, [mark]);
  const fromEngine = useCallback((range: SelectedLineRange | null) => {
    if (range === null) return choose(null, false);
    if (range === given.current) return;
    if (range.endSide && range.side !== range.endSide) { setNotice(t("conversation.oneSideOnly")); return; }
    choose(selectionAt(snapshot, { side: range.side === "deletions" ? "old" : "new",
      startLine: Math.min(range.start, range.end), endLine: Math.max(range.start, range.end) }), false);
  }, [snapshot, choose]);
  const selectedLines = useMemo<SelectedLineRange | null>(() => selection ? {
    side: selection.side === "old" ? "deletions" : "additions",
    start: selection.startLine, end: selection.endLine,
  } : mark, [selection, mark]);
  given.current = selectedLines;
  const pending = usePendingComments(snapshot);
  const view = useId();
  const writing = useWritingRange(view, snapshot);
  const pageKey = `${cwd}\0${snapshot.source}\0${file.path}`;
  const interaction = useMemo(() => ({ selectedLines, onLineSelected: fromEngine, wrap, pageKey }), [selectedLines, fromEngine, wrap, pageKey]);
  const rangeIsValid = typeof start === "number" && typeof end === "number" &&
    Number.isSafeInteger(start) && Number.isSafeInteger(end) && start >= 1 && end >= start;
  if (selection && (selection.snapshotId !== snapshot.snapshotId || selection.source !== snapshot.source ||
    selection.path !== snapshot.path)) {
    return <p role="status">{t("conversation.changedReopen")}</p>;
  }
  // 줄을 그대로 그리는 아주 큰 파일에는 줄 밑의 칸이 없다.
  const isDrawn = (lineSide: GitDiffSide, line: number) => selectablePatch(file) !== null
    && coordinates.some((row) => !row.hunk && (lineSide === "old" ? row.oldLine : row.newLine) === line);
  const contextShown = revealSelection || controlledSelection !== undefined;
  const action = selection && <DiffFeedbackAction view={view} cwd={cwd} snapshot={snapshot} selection={selection} coordinates={coordinates}>
    {!contextShown && <button type="button" className="button" onClick={() => setRevealSelection(true)}>{t("conversation.showAround")}</button>}
  </DiffFeedbackAction>;
  const actionDrawn = selection !== null && isDrawn(selection.side, selection.endLine);
  /** 줄마다 담은 의견, 쓰는 폼, 고른 줄의 단추의 차례이다. */
  const notes: (DiffLineNote & { readonly node: ReactNode[] })[] = [];
  const addNote = (key: string, noteSide: GitDiffSide, line: number, node: ReactNode) => {
    const box = <div key={key} className="line-note">{node}</div>;
    const at = notes.find((note) => note.side === noteSide && note.line === line);
    if (at) at.node.push(box); else notes.push({ side: noteSide, line, node: [box] });
  };
  for (const comment of pending) if (isDrawn(comment.side, comment.endLine)) {
    addNote(comment.attachmentId, comment.side, comment.endLine, <p data-testid="pending-comment"><span className="muted">{t("conversation.addedComment")}</span> {comment.feedback}</p>);
  }
  if (writing && isDrawn(writing.side, writing.endLine)) addNote("form", writing.side, writing.endLine, <FeedbackPlace />);
  const isWriting = selection && writing?.side === selection.side && writing.startLine === selection.startLine && writing.endLine === selection.endLine;
  if (selection && actionDrawn && !isWriting) addNote("action", selection.side, selection.endLine, action);
  return <section ref={root} className="snapshot-diff" data-testid="snapshot-diff" data-source={snapshot.source}>
    {tools?.stepper && hunks.length > 1 && createPortal(<span className="diff-stepper" onClick={(event) => event.preventDefault()}>
      <button type="button" className="icon-button" title={t("conversation.previousChange")} aria-label={t("conversation.previousChange")} onClick={() => stepHunk(-1)}><Icon name="chevronLeft" size={14} /></button>
      <span>{t("conversation.changePlace", { at: Math.max(hunkIndex, 0) + 1, total: hunks.length })}</span>
      <button type="button" className="icon-button" title={t("conversation.nextChange")} aria-label={t("conversation.nextChange")} onClick={() => stepHunk(1)}><Icon name="chevronRight" size={14} /></button>
    </span>, tools.stepper)}
    <div className="review-toolbar snapshot-toolbar" hidden={tools && !tools.shown}>
      {!tools && <>
        <button type="button" className="button" onClick={() => move("hunk", -1)} disabled={!hunks.length}>{t("conversation.previousChange")}</button>
        <button type="button" className="button" onClick={() => move("hunk", 1)} disabled={!hunks.length}>{t("conversation.nextChange")}</button>
        <span>{hunkIndex + 1}/{hunks.length}</span>
      </>}
      <input aria-label={t("conversation.findInChange")} placeholder={t("conversation.findInChange")} value={query}
        onChange={(event) => { setQuery(event.target.value); setMatchIndex(-1); }}
        onKeyDown={(event) => { if (event.key !== "Enter" || event.nativeEvent.isComposing) return;
          event.preventDefault(); move("match", event.shiftKey ? -1 : 1); }} />
      <button type="button" className="button" onClick={() => move("match", -1)} disabled={!matches.length}>{t("conversation.previousHit")}</button>
      <button type="button" className="button" onClick={() => move("match", 1)} disabled={!matches.length}>{t("conversation.nextHit")}</button>
      <span className="muted" title={t("conversation.findInChangeHint")}>{t("conversation.hitCount", { count: matches.length })}</span>
    </div>
    <div className="review-toolbar snapshot-toolbar" hidden={tools && !tools.shown}>
      <label>{t("conversation.side")} <select aria-label={t("conversation.sideToChoose")} value={side} onChange={(event) => {
        const value = event.target.value; if (value === "old" || value === "new") setSide(value);
      }}><option value="old">{t("conversation.old")}</option><option value="new">{t("conversation.new")}</option></select></label>
      <label>{t("conversation.firstLineShort")} <input aria-label={t("conversation.firstLineToChoose")} type="number" min={1} value={start} onChange={(event) => setStart(Number.isFinite(event.target.valueAsNumber) ? event.target.valueAsNumber : "")} /></label>
      <label>{t("conversation.lastLine")} <input aria-label={t("conversation.lastLineToChoose")} type="number" min={start || 1} value={end} onChange={(event) => setEnd(Number.isFinite(event.target.valueAsNumber) ? event.target.valueAsNumber : "")} /></label>
      <button type="button" className="button" disabled={!rangeIsValid}
        onClick={() => { if (rangeIsValid) choose(selectionAt(snapshot, { side, startLine: start, endLine: end })); }}>{t("conversation.showLines")}</button>
      {!tools && <label><input type="checkbox" checked={wrap} onChange={(event) => setWrap(event.target.checked)} />{t("conversation.wrapShort")}</label>}
      <label><input type="checkbox" checked={whitespace} onChange={(event) => setWhitespace(event.target.checked)} />{t("conversation.showSpaces")}</label>
    </div>
    {(["old", "new"] as const).map((contentSide) => {
      const info = snapshot.contents?.[contentSide];
      return info?.status === "unavailable" && <p key={contentSide} role="status">
        {contentSide === "old" ? t("conversation.oldNotChoosable", { reason: CONTEXT_REASON[info.reason] }) : t("conversation.newNotChoosable", { reason: CONTEXT_REASON[info.reason] })}
      </p>;
    })}
    {notice && <p role="status">{notice}</p>}
    {!actionDrawn && action}
    <DiffBody file={file} interaction={interaction} notes={notes} />
    {selection && contextShown && <SnapshotContext key={snapshot.snapshotId} cwd={cwd} snapshot={snapshot} selection={selection} git={git}
      whitespace={whitespace} reveal />}
  </section>;
}
