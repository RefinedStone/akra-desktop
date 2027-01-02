// 고른 시안 `65-context` 를 옮긴 것이다 (plan 65 V2). 답이 읽은 맥락, 프로젝트를 고르는 단추, 맥락 목록이 C 이고, 구조 보기가 D 이다.
// 맥락의 글은 자료이다. 늘 글로만 그린다.
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";

import { label, owner } from "./manyProjects";
import type { CalledBot, ProjectView, Said, WorkView } from "../../shared/akraWork";
import { t, type Key } from "../../shared/i18n";
import type { Lend, ListContextResult, ListedPiece, Piece, PieceKind, PieceStatus, ReadPiece, SourceKind } from "../../shared/projectContext";
import { useCompositionCommit } from "../conversation/useCompositionCommit";
import { askConfirm } from "../design/askConfirm";
import { NAMES as ENGINE_NAMES } from "../views/EngineSettingsRows";
import { endEdit, pickProject, pieceKey, saveEdit, shownEdits, startEdit, typeEdit, useAkraSurface, type AkraSurfaceSource, type PieceEdit } from "./akraSurface";
import type { ContextSource } from "./contextSource";
import { canPick, charCount, contextFailure, type ContextFailure, type ContextSnapshot, dayOf, hidesText, MAX_PIECE_CHARS, pieceAt, projectName, projectOf, projectOfWork, saidNumber, talkedProjects, talkPlace, workProjectName } from "./contextView";

const KIND: Record<PieceKind, Extract<Key, `akra.context.kind.${string}`>> = { decision: "akra.context.kind.decision", fact: "akra.context.kind.fact", method: "akra.context.kind.method", state: "akra.context.kind.state" };
/** 할 말이 있는 상태만 보인다. */
const STATUS: Partial<Record<PieceStatus, "akra.context.needsReview" | "akra.context.checking">> = { needsReview: "akra.context.needsReview", checking: "akra.context.checking" };
const FROM = {
  said: "akra.context.from.said", talk: "akra.context.from.talk", commit: "akra.context.from.commit", pull_request: "akra.context.from.pull",
  file: "akra.context.from.file", document: "akra.context.from.document", web: "akra.context.from.web",
} as const satisfies Record<SourceKind, Key>;

/** 결정의 글은 "네" 처럼 짧을 수 있어서 물음을 함께 보인다. */
const wordsOf = ({ ask, text }: Pick<Piece, "ask" | "text">) => ask ? `${ask} — ${text}` : text;

/** 원본의 자리를 연다. 원본이 없으면 거짓이고, 있는지 모르면 던진다. */
export type OpenSource = (piece: Pick<Piece, "sourceKind" | "sourceRef">) => Promise<boolean>;

function Source({ piece, status, open }: { piece: Piece | ReadPiece; status: PieceStatus; open: OpenSource }) {
  const [state, setState] = useState<"idle" | "opening" | "missing" | "failed">("idle");
  // 말한 날을 모르는 대화는 읽은 날을 그렇다고 적는다.
  const label = t(piece.sourceKind === "talk" && piece.saidAt === undefined ? "akra.context.from.talkRead" : FROM[piece.sourceKind], { date: dayOf(pieceAt(piece)) });
  if (state === "missing" || status === "sourceMissing") return <span role="status" data-testid="akra-source-missing">{label} · {t("akra.context.sourceMissing")}</span>;
  // 다른 원본의 이름은 아직 모양이 정해지지 않았다. 무엇에서 왔는지만 보인다.
  const known = piece.sourceKind === "talk" ? talkPlace(piece.sourceRef) : piece.sourceKind === "said" ? saidNumber(piece.sourceRef) : null;
  if (piece.sourceKind === "document" && /^https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/blob\/[a-f0-9]{40,64}\/docs\/validation\/[\w.-]+\.md#L\d+$/.test(piece.sourceRef)) {
    return <button type="button" className="akra-link" data-testid="akra-verdict" onClick={() => window.akra.github.openExternal(piece.sourceRef)}>{label} ↗</button>;
  }
  if (known === null) return <span>{label}</span>;
  const press = async () => {
    setState("opening");
    try { setState(await open(piece) ? "idle" : "missing"); } catch { setState("failed"); }
  };
  return <>
    <button type="button" className="akra-link" disabled={state === "opening"} title={t("akra.context.openSource")} data-testid="akra-source" onClick={() => void press()}>{label}</button>
    {state === "failed" && <span role="alert"> {t("akra.context.openFailed")}</span>}
  </>;
}

/** 맥락 한 줄이다. `project` 는 여러 프로젝트가 섞인 곳에서만 준다. */
function PieceRow({ piece, status, project, open, children }: { piece: Piece | ReadPiece; status: PieceStatus; project?: string | null; open: OpenSource; children?: ReactNode }) {
  const note = STATUS[status];
  return <li className="akra-piece" data-testid="akra-piece">
    <span className="akra-kind">{t(KIND[piece.kind])}</span>
    <span className="akra-grow">{project && <b>{project} </b>}{piece.ask && <span className="akra-dim">{piece.ask} — </span>}{piece.text}
      <span className="akra-dim"> · <Source piece={piece} status={status} open={open} />{note && ` · ${t(note)}`}</span>{children}</span>
  </li>;
}

/** 답이 읽은 맥락이다. 목록이 그 뒤에 바뀌어도 답에 적힌 그때의 글을 보인다. */
export function ReadContext({ pieces, context, open }: { pieces: readonly ReadPiece[]; context: ListContextResult; open: OpenSource }) {
  const names = [...new Set(pieces.map((piece) => projectName(projectOf(context, piece.projectId))))].filter((name) => name !== null);
  return <details className="akra-read" data-testid="akra-read">
    <summary>{names.length ? t("akra.context.readOf", { projects: names.join(", "), count: pieces.length }) : t("akra.context.read", { count: pieces.length })}</summary>
    <ul>{pieces.map((piece) => {
      const project = projectOf(context, piece.projectId);
      const key = JSON.stringify([piece.projectId, piece.pieceId]);
      return !project || project.locked ? <li key={key} className="akra-piece">{t("akra.context.lockedPiece")}</li>
        : <PieceRow key={key} piece={piece} status={piece.status} project={projectName(project)} open={open} />;
    })}</ul>
  </details>;
}

/** 어느 프로젝트인지 묻는 말의 단추이다. 끝난 물음의 단추는 누를 수 없다. */
export function Candidates({ ask, said, context, source, children }: { ask: Said; said: readonly Said[]; context: ListContextResult; source: AkraSurfaceSource; children: ReactNode }) {
  const busy = useAkraSurface((state) => state.sending || state.sendFailed === "unknown");
  const [sent, setSent] = useState(false);
  const open = canPick(said, ask);
  // 물은 뒤에 잠그거나 지운 프로젝트일 수 있다.
  const options = ask.projectCandidates!.filter(({ projectId }) => projectOf(context, projectId)?.locked === false);
  const pick = async (projectId: string, text: string) => {
    setSent(true);
    await pickProject(source, { text, workspace: ask.workspace, projectId, questionNumber: ask.number });
    if (useAkraSurface.getState().sendFailed) setSent(false);
  };
  return <div className="akra-choice" data-closed={!open || !options.length || undefined} data-testid="akra-candidates">
    {children}
    {options.length > 0 && <div className="akra-options">{options.map(({ projectId, name }) =>
      <button key={projectId} type="button" disabled={!open || busy || sent} data-testid={`akra-project-${projectId}`} onClick={() => void pick(projectId, name)}>{name}</button>)}</div>}
    {open && ask.projectCandidates!.some(({ projectId }) => projectOf(context, projectId)?.locked) && <p className="akra-dim">{t("akra.context.hasLocked")}</p>}
  </div>;
}

function EditPiece({ edit, source }: { edit: PieceEdit; source: ContextSource }) {
  const key = pieceKey(edit.piece);
  const first = useRef<HTMLTextAreaElement>(null);
  const ime = useCompositionCommit();
  // 잠금이 풀리거나 다시 접속해서 돌아온 칸은, 다른 칸에 쓰는 사람의 초점을 빼앗지 않는다.
  useEffect(() => { if (document.activeElement === document.body) first.current?.focus(); }, []);
  const decision = edit.piece.kind === "decision";
  const count = charCount(edit.text.trim());
  const save = (event: FormEvent) => { event.preventDefault(); void saveEdit(source, key); };
  return <li className="akra-piece" data-testid="akra-edit"><form className="akra-choice akra-edit akra-grow" onSubmit={save}>
    {decision && <label>{t("akra.context.ask")}<input value={edit.ask} readOnly={edit.saving} data-testid="akra-edit-ask" {...ime.props}
      onKeyDown={(event) => void ime.isCommitKey(event)} onChange={(event) => typeEdit(key, { ask: event.target.value })} /></label>}
    <label>{t(decision ? "akra.context.answer" : "akra.context.text")}
      <textarea ref={first} rows={3} value={edit.text} readOnly={edit.saving} data-testid="akra-edit-text" onChange={(event) => typeEdit(key, { text: event.target.value })} /></label>
    {count > MAX_PIECE_CHARS && <p role="alert">{t("akra.context.tooLong", { count })}</p>}
    {edit.failure && <p role="alert" data-testid="akra-edit-failed">{t(edit.failure)} {t("akra.context.kept")}</p>}
    <div className="akra-options">
      <button type="submit" disabled={edit.saving || count === 0 || count > MAX_PIECE_CHARS || (decision && !edit.ask.trim())} data-testid="akra-edit-save">{t(edit.saving ? "common.saving" : "akra.context.save")}</button>
      <button type="button" disabled={edit.saving} onClick={() => endEdit(key)} data-testid="akra-edit-cancel">{t("common.cancel")}</button>
    </div>
  </form></li>;
}

function ListedRow({ listed: { piece, status }, generation, source, open }: { listed: ListedPiece; generation: number; source: ContextSource; open: OpenSource }) {
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<ContextFailure | null>(null);
  const reference = { piece: { pieceId: piece.id, projectId: piece.projectId }, expectedGeneration: generation };
  const change = async (send: () => Promise<void>) => {
    setBusy(true); setFailure(null);
    try { await send(); } catch (error) { setFailure(contextFailure(error)); }
    setBusy(false);
  };
  const remove = async () => {
    if (await askConfirm(t("akra.context.deleteConfirm", { text: piece.text }), t("akra.context.delete"))) await change(() => source.remove(reference));
  };
  return <PieceRow piece={piece} status={status} open={open}>
    {piece.pinned && <span className="akra-dim"> · {t("common.pinned")}</span>}
    <span className="akra-piece-tools">
      <button type="button" className="akra-link" disabled={busy} onClick={() => startEdit(piece)} data-testid="akra-piece-edit">{t("akra.context.edit")}</button>
      <button type="button" className="akra-link" disabled={busy} onClick={() => void change(() => source.pin({ ...reference, pinned: !piece.pinned }))} data-testid="akra-piece-pin">{t(piece.pinned ? "common.unpin" : "common.pin")}</button>
      <button type="button" className="akra-link" disabled={busy} onClick={() => void remove()} data-testid="akra-piece-delete">{t("akra.context.delete")}</button>
    </span>
    {failure && <span role="alert" className="akra-note" data-testid="akra-piece-failed">{t(failure)}</span>}
  </PieceRow>;
}

/** 한 프로젝트의 맥락 목록이다. */
export function ContextList({ projectId, context, source, open }: { projectId: string; context: ListContextResult | null | undefined; source: ContextSource; open: OpenSource }) {
  const edits = useAkraSurface((state) => state.edits);
  const listed = context?.projects.find(({ project }) => project.id === projectId);
  const pieces = listed && !listed.project.locked ? context!.pieces.filter(({ piece }) => piece.projectId === projectId).sort((a, b) => pieceAt(b.piece) - pieceAt(a.piece)) : [];
  // 고치는 동안 목록에서 사라진 것이다. 쓴 글은 남긴다.
  const lost = shownEdits(edits, context).filter(({ piece }) => piece.projectId === projectId && !pieces.some((each) => pieceKey(each.piece) === pieceKey(piece)));
  const rows: ListedPiece[] = [...lost.map(({ piece }) => ({ piece, status: "current" as const })), ...pieces];
  return <section className="akra-context" data-testid="akra-context">
    <h3>{listed && !listed.project.locked ? t("akra.context.of", { project: listed.project.name }) : t("akra.context.title")}
      {listed && !listed.project.locked && <span className="akra-dim">{t("akra.context.talks", { count: listed.talks })}</span>}</h3>
    {listed?.project.locked && <p className="akra-dim">{t("akra.context.hasLocked")}</p>}
    <ul>
      {rows.map((each) => {
        const key = pieceKey(each.piece), edit = edits[key];
        return edit ? <EditPiece key={key} edit={edit} source={source} /> : <ListedRow key={key} listed={each} generation={listed!.project.generation} source={source} open={open} />;
      })}
    </ul>
    {listed && !listed.project.locked && !rows.length && <p className="akra-dim">{t("akra.context.none")}</p>}
  </section>;
}

type BotKey = Extract<Key, `akra.bot.${string}`>;
const ROLE: Record<CalledBot["role"], BotKey> = {
  plan: "akra.bot.plan", split: "akra.bot.split", build: "akra.bot.build", review: "akra.bot.review", explore: "akra.bot.explore", research: "akra.bot.research", read: "akra.bot.read",
};
/** 닫힌 시도와 통과한 시도는 여기에 오지 않는다. */
const DOING: Partial<Record<CalledBot["state"], BotKey>> = {
  sending: "akra.bot.sending", thrown: "akra.bot.thrown", looking: "akra.bot.looking", again: "akra.bot.again", quiet: "akra.bot.quiet",
};

/** 구조 보기이다: 남는 맥락과, 일하고 사라지는 봇. */
export function ContextMap({ said, works, context, source, projects }: { projects?: readonly ProjectView[]; said: readonly Said[]; works: readonly WorkView[]; context: ContextSnapshot; source: ContextSource }) {
  const [lends, setLends] = useState<readonly Lend[] | "failed">([]);
  const [again, setAgain] = useState(0);
  const bots = works.flatMap((view) => (view.bots ?? []).map((bot) => ({
    ...bot, home: projects ? owner(projects, view.work)?.id : projectOfWork(context, view.work)?.id,
    name: `${projects ? label(owner(projects, view.work)) : workProjectName(context, view.work)} ${t(ROLE[bot.role])}`,
    what: view.work.chunks.find((chunk) => chunk.id === bot.chunkId && !hidesText(context, view, chunk.id))?.title ?? view.work.goal,
  })));
  const attempts = JSON.stringify(bots.map((bot) => bot.attemptId));
  useEffect(() => {
    let shown = true;
    const ids = JSON.parse(attempts) as string[];
    if (!ids.length) setLends([]);
    else void source.lends(ids).then((read) => { if (shown) setLends(read); }, () => { if (shown) setLends("failed"); });
    return () => { shown = false; };
  }, [source, attempts, context, again]);
  const lent = lends === "failed" ? [] : lends;
  const shelves = (projects ? projects.map(p => p.id) : [...new Set([...talkedProjects(said), ...lent.map(({ piece }) => piece.projectId)])])
    .flatMap((id) => projectOf(context, id) ?? []).filter((project) => !project.locked);
  return <div className="akra-map-columns" data-testid="akra-map">
    <section className="akra-column">
      <header className="akra-map-head">
        <h2>{t("akra.context.title")}</h2>
        <p>{t("akra.map.kept")}</p>
      </header>
      <div className="akra-scroll">
        {!shelves.length && <p className="akra-dim">{t("akra.map.noProjects")}</p>}
        {shelves.map((project) => <div key={project.id} className="akra-shelf"><h3>{project.name}</h3>
          <ul>{context.pieces.filter(({ piece }) => piece.projectId === project.id).map(({ piece, status }) => {
            const borrowers = bots.filter((bot) => lent.some((lend) => lend.attemptId === bot.attemptId && lend.piece.projectId === piece.projectId && lend.piece.pieceId === piece.id));
            const note = STATUS[status];
            return <li key={piece.id} className="akra-piece" data-lent={borrowers.length > 0 || undefined}>
              <span className="akra-grow">{wordsOf(piece)}{note && <span className="akra-dim"> · {t(note)}</span>}
                {borrowers.length > 0 && <span className="akra-lent-to">{t("akra.map.lentTo", { bots: borrowers.map((bot) => bot.name).join(", ") })}</span>}</span>
            </li>;
          })}</ul></div>)}
        {context.projects.some(({ project }) => project.locked) && <p className="akra-dim">{t("akra.context.hasLocked")}</p>}
      </div>
    </section>
    <section className="akra-column">
      <header className="akra-map-head">
        <h2>{t("akra.map.bots")}</h2>
        <p>{t("akra.map.gone")}</p>
      </header>
      <div className="akra-scroll">
        {!bots.length && <p className="akra-dim">{t("akra.map.noBots")}</p>}
        {lends === "failed" && <div className="akra-line"><p role="alert">{t("akra.map.lendsFailed")}</p>
          <button type="button" className="akra-link" onClick={() => setAgain(again + 1)}>{t("common.retry")}</button></div>}
        <ul className="akra-bots">{bots.map((bot) => <li key={bot.attemptId} className="akra-bot" data-testid="akra-bot">
          <div className="akra-line"><strong className="akra-grow">{bot.name}</strong><span className="akra-dim">{ENGINE_NAMES[bot.engine]}</span></div>
          <p>{bot.what}{DOING[bot.state] && <span className="akra-dim"> · {t(DOING[bot.state]!)}</span>}</p>
          <ul className="akra-lent" aria-label={t("akra.map.lent")}>{lent.filter((lend) => lend.attemptId === bot.attemptId).map(({ piece }) => {
            const project = projectOf(context, piece.projectId), other = piece.projectId !== bot.home, name = projectName(project);
            const text = !project || project.locked ? null : wordsOf(piece);
            return <li key={JSON.stringify([piece.projectId, piece.pieceId])} data-other={other || undefined} title={text ?? undefined}>
              {other && name && <b>{t("akra.map.lentFrom", { project: name })} </b>}{text ?? (other ? null : t("akra.context.lockedPiece"))}</li>;
          })}</ul>
        </li>)}</ul>
      </div>
    </section>
  </div>;
}
