import { Fragment, useContext, useEffect, useMemo, useState } from "react";
import { formatAkraReference, parseAkraReference } from "../../shared/akraReference";
import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { isRemoteExecution } from "../session/akraExecution";
import { openAkraReference } from "../session/akraReferences";
import { useConversationStore } from "../session/desktopStore";
import { hasLocalFiles } from "../session/localConversation";
import { openReview } from "../session/uiStore";
import { AnswerFilesContext } from "./answerFile";
import { totalCounts, type TurnDiffFileSource, turnDiffSources } from "./diff";
import { DiffBody, DiffCounts, KIND_LABEL } from "./DiffView";
import { otherRepositories } from "./reviewRepositories";
import type { TurnView } from "./transcript";
import { TurnDiffContext } from "./TurnDiffContext";
import type { TurnDiffScope } from "./turnDiffSnapshot";
import { type TurnFile, turnFiles } from "./turnFiles";

/** 카드가 답을 밀어내지 않게 이만큼만 보이고 나머지는 접는다. */
const SHOWN_FILES = 5;

function reviewReference({ workspacePath }: TurnFile) {
  const reference = workspacePath === null ? null : parseAkraReference(formatAkraReference({ kind: "review", path: workspacePath }));
  return reference?.kind === "review" ? reference : null;
}

/** 모델에 준 줄 범위를 확인하는 도구이다. 펼칠 때만 원문을 고정한다. */
function TurnSource({ source, scope }: { source: TurnDiffFileSource; scope: TurnDiffScope }) {
  const [open, setOpen] = useState(false);
  return (
    <details className="diff-hint" open={open} onToggle={(event) => setOpen(event.currentTarget.open)} data-testid="turn-source-toggle">
      <summary className="muted">{t("conversation.readWithNumbers")}</summary>
      {open && <TurnDiffContext source={source} scope={scope} />}
    </details>
  );
}

function TurnFileRow({ file, scope, reviewable, open, onOpen }: { file: TurnFile; scope: TurnDiffScope | null; reviewable: boolean; open: boolean; onOpen(open: boolean): void }) {
  const local = useContext(AnswerFilesContext);
  const changes = file.edits.map((edit) => edit.file);
  const kind = changes.at(-1)!.kind === "delete" ? "delete" : changes.some((change) => change.kind === "add") ? "add" : "update";
  const from = changes.find((change) => change.movePath)?.path;
  const counts = totalCounts(changes);
  const reference = reviewable ? reviewReference(file) : null;
  return (
    <details className="diff-file" data-testid="diff-file" open={open} onToggle={(event) => onOpen(event.currentTarget.open)}>
      <summary title={from ? `${from} → ${file.path}` : file.path} data-file={file.path}>
        <span className={`diff-kind diff-kind-${kind}`}>{from ? t("conversation.moved") : KIND_LABEL[kind]}</span>
        <code>{file.name}</code>
        <span className="diff-folder muted">{file.folder}</span>
        <DiffCounts added={counts.added} removed={counts.removed} />
        {reference ? (
          <button type="button" className="icon-button" aria-label={t("conversation.openInReview", { path: reference.path })} title={t("conversation.openReviewPanel")}
            onClick={(event) => { event.preventDefault(); openAkraReference(reference); }}><Icon name="chevronRight" size={13} /></button>
        ) : local && kind !== "delete" && (
          <button type="button" className="icon-button" aria-label={t("conversation.openNamedFile", { name: file.name })} title={t("common.openFile")}
            onClick={(event) => { event.preventDefault(); local.files.open(local.folder, { path: file.path, line: null }); }}><Icon name="popOut" size={13} /></button>
        )}
      </summary>
      {open && file.edits.map((edit, index) => (
        <Fragment key={edit.origin}>
          {file.edits.length > 1 && <p className="diff-hint muted">{t("conversation.changeNumber", { number: index + 1 })}</p>}
          <DiffBody file={edit.file} />
          {scope && <TurnSource source={edit} scope={scope} />}
        </Fragment>
      ))}
    </details>
  );
}

/** 작업 폴더 밖의 파일이 있는 폴더이다. 그 폴더가 저장소이면 변경 패널에서 볼 수 있다. */
function OutsideFolder({ folder, files, threadId, cwd }: { folder: string; files: readonly TurnFile[]; threadId: string | null; cwd: string | null }) {
  const [root, setRoot] = useState<string | null>(null);
  const paths = JSON.stringify(files.filter((file) => file.workspacePath === null).map((file) => file.path).slice(0, 100));
  useEffect(() => {
    let live = true;
    if (cwd !== null) otherRepositories(window.akra, cwd, JSON.parse(paths) as string[]).then(([first]) => { if (live) setRoot(first ?? null); }, () => undefined);
    return () => { live = false; };
  }, [paths, cwd]);
  return (
    <div className="diff-root">
      <span className="muted" data-testid="turn-changes-outside">{[t("conversation.outsideFolder"), folder].filter(Boolean).join(" · ")}</span>
      {root && threadId && <button type="button" className="button" title={root} data-testid="turn-changes-outside-review" onClick={() => openReview({ threadId, folder: root })}>{t("conversation.reviewChanges")}</button>}
    </div>
  );
}

/** Historical source stays in the conversation's host store, including remote conversations. */
export function TurnChanges({ turn }: { readonly turn: TurnView }) {
  const hostId = useConversationStore(state => state.connection?.endpoint ?? null);
  const threadId = useConversationStore(state => state.transcript?.threadId ?? null);
  // A remote tool host's changes are not this PC's files (plan 38 §5.6): no local scope, no review panel.
  const remote = useConversationStore(state => isRemoteExecution(state.transcript?.execution));
  const cwd = useConversationStore(state => state.transcript?.cwd ?? null);
  /** 변경 패널은 파일이 이 PC 에 있는 대화만 본다. */
  const reviewable = useConversationStore(state => hasLocalFiles(state.sourceHost)) && !remote;
  const [all, setAll] = useState(false);
  const [opened, setOpened] = useState<ReadonlySet<string>>(new Set());
  const sources = useMemo(() => turnDiffSources(turn.diff, turn.items), [turn.diff, turn.items]);
  const { files, outside } = useMemo(() => turnFiles(sources, cwd), [sources, cwd]);
  const scope = useMemo(() => remote || threadId === null || cwd === null ? null
    : { hostId, threadId, cwd, turnId: turn.id }, [remote, hostId, threadId, cwd, turn.id]);
  if (files.length === 0) return null;
  const counts = totalCounts(sources.map(source => source.file));
  // 하나만 남기고 접지 않는다. 일하는 동안 파일이 늘어도 펼쳐서 읽는 줄은 남는다.
  const folds = files.length > SHOWN_FILES + 1;
  const shown = folds && !all ? files.filter((file, index) => index < SHOWN_FILES || opened.has(file.path)) : files;
  const hidden = files.length - shown.length;
  const setOpen = (path: string, open: boolean) => setOpened((before) => {
    if (before.has(path) === open) return before;
    const next = new Set(before);
    if (open) next.add(path); else next.delete(path);
    return next;
  });
  const firstOutside = shown.find((file) => file.workspacePath === null);
  return <div className="changes-card" data-testid="turn-changes">
    <header>
      <Icon name="diff" /><span>{t("conversation.filesChanged", { count: files.length })}</span>
      <DiffCounts added={counts.added} removed={counts.removed} />
      {/* 변경 패널은 작업 폴더만 보인다. */}
      {reviewable && files.some((file) => file.workspacePath !== null) && <button type="button" className="button" onClick={() => openReview()}>{t("conversation.reviewChanges")}</button>}
    </header>
    <div className="diff-file-list">
      {shown.map((file) => (
        <Fragment key={file.path}>
          {file === firstOutside && <OutsideFolder folder={outside} files={files} threadId={threadId} cwd={reviewable ? cwd : null} />}
          <TurnFileRow file={file} scope={scope} reviewable={reviewable} open={opened.has(file.path)} onOpen={(open) => setOpen(file.path, open)} />
        </Fragment>
      ))}
      {folds && <button type="button" className="ghost diff-fold" aria-expanded={hidden === 0} onClick={() => { setAll(hidden > 0); if (hidden === 0) setOpened(new Set()); }} data-testid="turn-changes-fold">
        {hidden === 0 ? t("common.collapse") : t("conversation.moreFiles", { count: hidden })}
      </button>}
    </div>
  </div>;
}
