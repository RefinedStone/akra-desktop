// 파일 변경 표시이다 (R1). 줄은 파일을 펼쳤을 때만 그린다. 긴 대화에 변경이 수백 개 있어도 가볍게 유지한다.
import { Component, Fragment, lazy, Suspense, useState, type ReactNode } from "react";
import type { SelectedLineRange } from "@pierre/diffs";

import type { GitPictures } from "../../shared/bridge";
import { locale, t } from "../../shared/i18n";
import { ChangedPictures, isPicturePath } from "./ChangedPictures";
import { type DiffFile, type DiffLine, patchText } from "./diff";
import { setDiffStyle, useDiffStyle } from "./diffStyle";

const PatchDiffView = lazy(() => import("./PatchDiffView"));

/** 줄 바로 밑에 놓는 것이다. */
export interface DiffLineNote { readonly side: "old" | "new"; readonly line: number; readonly node: ReactNode }

export interface DiffInteraction {
  readonly selectedLines: SelectedLineRange | null;
  readonly onLineSelected: (range: SelectedLineRange | null) => void;
  readonly wrap: boolean;
  /** 아주 긴 diff 에서 보던 쪽을 기억하는 이름이다. */
  readonly pageKey?: string;
}

/** 이 줄 수를 넘는 파일은 줄을 그대로 그린다. 문법 색과 좌우 비교의 계산이 화면을 멈추지 않게 한다. */
const PATCH_VIEW_LINE_LIMIT = 5000;

/** 한 페이지의 표시 상한이다. 큰 파일도 전체 행을 한 번에 DOM에 넣지 않는다. */
const INITIAL_LINE_LIMIT = 1000;

export const KIND_LABEL: Record<DiffFile["kind"], string> = { add: t("conversation.added"), delete: t("conversation.deleted"), update: t("conversation.modified") };
const LINE_MARKER: Record<DiffLine["kind"], string> = { add: "+", del: "-", context: " ", hunk: "", meta: "" };

export function DiffCounts({ added, removed }: { added: number; removed: number }) {
  return (
    <span className="diff-counts">
      <span className="diff-count-add">+{added}</span> <span className="diff-count-del">-{removed}</span>
    </span>
  );
}

/** 보던 쪽의 첫 줄이다. 변경 패널을 닫았다 열어도 같은 쪽을 보인다. 창의 메모리에만 둔다. */
const pages = new Map<string, number>();

function DiffLines({ lines, wrap = false, pageKey }: { lines: DiffLine[]; wrap?: boolean; pageKey?: string }) {
  const [offset, setOffset] = useState(() => {
    const first = pageKey === undefined ? 0 : pages.get(pageKey) ?? 0;
    return first < lines.length ? first : 0;
  });
  const show = (first: number) => {
    setOffset(first);
    if (pageKey !== undefined) pages.set(pageKey, first);
  };
  const shown = lines.slice(offset, offset + INITIAL_LINE_LIMIT);
  return (
    <div className="diff-lines" data-testid="diff-lines">
      {shown.map((line, index) => (
        <div key={offset + index} className={`diff-line diff-${line.kind}`}
          style={{ whiteSpace: wrap ? "pre-wrap" : "pre", minWidth: wrap ? 0 : "max-content", overflowWrap: wrap ? "anywhere" : "normal" }}>
          <span className="diff-marker">{LINE_MARKER[line.kind]}</span>
          {line.text}
        </div>
      ))}
      {lines.length > INITIAL_LINE_LIMIT && <div className="review-toolbar">
        <button type="button" className="diff-more" disabled={offset === 0}
          onClick={() => show(Math.max(0, offset - INITIAL_LINE_LIMIT))}>{t("conversation.linesBefore", { count: INITIAL_LINE_LIMIT })}</button>
        <span>{t("conversation.linesShown", { total: lines.length.toLocaleString(locale()), from: (offset + 1).toLocaleString(locale()), to: (offset + shown.length).toLocaleString(locale()) })}</span>
        <button type="button" className="diff-more" disabled={offset + shown.length >= lines.length}
          onClick={() => show(offset + INITIAL_LINE_LIMIT)}>{t("conversation.linesAfter", { count: INITIAL_LINE_LIMIT })}</button>
      </div>}
    </div>
  );
}

/** 새 표시가 그리다가 실패하면 줄을 그대로 그린 것을 보인다. diff 하나의 실패가 대화 화면을 지우지 않게 한다. */
class PatchBoundary extends Component<{ fallback: ReactNode; children: ReactNode }, { failed: boolean }> {
  override state = { failed: false };

  static getDerivedStateFromError(): { failed: boolean } {
    return { failed: true };
  }

  override render(): ReactNode {
    return this.state.failed ? this.props.fallback : this.props.children;
  }
}

/** 문법 색과 줄 선택이 있는 표시로 그릴 patch 이다. 그렇게 그릴 수 없으면 null 이다. */
export function selectablePatch(file: DiffFile): string | null {
  return file.lines.length <= PATCH_VIEW_LINE_LIMIT ? patchText(file) : null;
}

/**
 * 파일 하나의 변경이다. 문법 색과 좌우 비교가 있는 표시로 그린다 (P-12).
 * 줄 번호가 없는 변경, 아주 긴 변경, 표시를 불러오는 동안과 실패한 때는 줄을 그대로 그린다.
 */
export function DiffBody({ file, interaction, notes = [] }: { file: DiffFile; interaction?: DiffInteraction; notes?: readonly DiffLineNote[] }) {
  const plain = <>
    {notes.map(({ side, line, node }) => <Fragment key={`${side}:${line}`}>{node}</Fragment>)}
    {interaction && <p role="status">{t("conversation.typeLines")}</p>}
    <DiffLines key={file.path} lines={file.lines} wrap={interaction?.wrap} pageKey={interaction?.pageKey} />
  </>;
  const patch = selectablePatch(file);
  if (patch === null) return plain;
  return (
    <PatchBoundary fallback={plain}>
      <Suspense fallback={plain}>
        <PatchDiffView patch={patch} fallback={plain} interaction={interaction} notes={notes} />
      </Suspense>
    </PatchBoundary>
  );
}

/** 좌우 비교와 한 줄 보기를 바꾼다. 모든 diff 에 적용된다. */
export function DiffStyleToggle() {
  const style = useDiffStyle();
  return (
    <button
      type="button"
      className="button diff-style-toggle"
      aria-pressed={style === "split"}
      onClick={() => setDiffStyle(style === "split" ? "unified" : "split")}
      data-testid="diff-style-toggle"
    >
      {style === "split" ? t("conversation.oneColumn") : t("conversation.twoColumns")}
    </button>
  );
}

/** 줄이 없는 변경이다. 빈 칸으로 두지 않고 무엇이 바뀌었는지 말한다. */
function DiffWithoutLines({ file, pictures }: { file: DiffFile; pictures: CommitPictures | undefined }) {
  const note = <div className="muted diff-hint">{file.binary ? t("conversation.binaryFile") : file.movePath ? t("conversation.onlyRenamed")
    : file.kind === "update" ? t("conversation.noLineChangesMode") : t("conversation.emptyFile")}</div>;
  const path = file.movePath ?? file.path;
  return file.binary && pictures && isPicturePath(path) ? <ChangedPictures path={path} read={() => pictures(file)}>{note}</ChangedPictures> : note;
}

/** 커밋에 있는 그림의 앞과 뒤를 읽는다. */
type CommitPictures = (file: DiffFile) => Promise<GitPictures>;

function DiffFileView({ file, defaultOpen, oneLine, pictures }: { file: DiffFile; defaultOpen: boolean; oneLine: boolean; pictures: CommitPictures | undefined }) {
  const [open, setOpen] = useState(defaultOpen);
  const nameAt = oneLine ? Math.max(file.path.lastIndexOf("/"), file.path.lastIndexOf("\\")) + 1 : 0;
  return (
    <details className="diff-file" data-testid="diff-file" open={open} onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary title={file.movePath ? `${file.path} → ${file.movePath}` : file.path} data-file={file.movePath ?? file.path}>
        <span className={`diff-kind diff-kind-${file.kind}`}>{file.movePath ? t("conversation.moved") : KIND_LABEL[file.kind]}</span>
        <code>{file.path.slice(nameAt)}</code>
        {file.movePath && (
          <>
            {" → "}
            <code>{file.movePath}</code>
          </>
        )}
        {oneLine && <span className="diff-folder muted">{file.path.slice(0, Math.max(nameAt - 1, 0))}</span>}
        <DiffCounts added={file.added} removed={file.removed} />
      </summary>
      {open && (file.lines.length > 0 ? <DiffBody file={file} /> : <DiffWithoutLines file={file} pictures={pictures} />)}
    </details>
  );
}

/** `oneLine` 은 이름과 폴더를 한 줄에 보인다. 폴더가 잘릴 수 있으므로, 경로를 보고 허락하는 곳에는 쓰지 않는다. */
export function DiffFileList({ files, defaultOpen = false, oneLine = false, pictures }: {
  files: readonly DiffFile[]; defaultOpen?: boolean; oneLine?: boolean; pictures?: CommitPictures;
}) {
  return (
    <div className="diff-file-list">
      {files.map((file, index) => (
        <DiffFileView key={`${index}:${file.path}`} file={file} defaultOpen={defaultOpen} oneLine={oneLine} pictures={pictures} />
      ))}
    </div>
  );
}
