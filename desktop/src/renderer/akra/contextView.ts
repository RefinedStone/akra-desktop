// 맥락 화면이 보이는 것을 정하는 순수 함수이다. 화면 모듈을 가져오지 않는다 (node 시험용).
import type { Said, Work, WorkView } from "../../shared/akraWork";
import { locale, t, type Key } from "../../shared/i18n";
import { PROJECT_DISABLED, TALK_PROVIDERS, type ListContextResult, type Piece, type Project, type TalkProvider } from "../../shared/projectContext";
import { samePath } from "../git/gitGraph";
import { JsonRpcError } from "../rpc/jsonRpcClient";

/** 원본인 지난 대화의 자리이다. 말의 이름에 턴이 없으면 `turnId` 가 null 이고 대화만 연다. */
export interface TalkPlace { readonly provider: TalkProvider; readonly threadId: string; readonly turnId: string | null }

/** `codex:<대화 id>:<말의 이름>` 이다. 말의 이름은 `["turn","item"]` 모양의 글이라 안에 `:` 이 있을 수 있다. */
export function talkPlace(sourceRef: string): TalkPlace | null {
  const [name, threadId] = sourceRef.split(":", 2);
  const provider = TALK_PROVIDERS.find((each) => each === name);
  if (!provider || !threadId) return null;
  return { provider, threadId, turnId: turnOf(sourceRef.slice(provider.length + threadId.length + 2)) };
}

function turnOf(itemId: string): string | null {
  try {
    const item: unknown = JSON.parse(itemId);
    return Array.isArray(item) && typeof item[0] === "string" && item[0] ? item[0] : null;
  } catch { return null; }
}

/** 사람의 말이 원본이면 그 말의 번호이다. */
export function saidNumber(sourceRef: string): number | null {
  return /^[1-9]\d*$/.test(sourceRef) ? Number(sourceRef) : null;
}

const offers = (ask: Said, projectId: string | undefined) => ask.projectCandidates?.some((each) => each.projectId === projectId) ?? false;
const after = (said: readonly Said[], ask: Said) => said.filter((line) => line.number > ask.number && line.workspace === ask.workspace);
const picked = (said: readonly Said[], ask: Said) => after(said, ask).some((line) => offers(ask, line.projectId) && (line.questionNumber ?? ask.number) === ask.number);

/** 아직 답을 기다리는 물음인가. 뒤에 고른 말이 있거나 더 새 물음이 같은 후보를 보이면 끝난 물음이다. */
export function canPick(said: readonly Said[], ask: Said): boolean {
  return !picked(said, ask) && !after(said, ask).some((line) => line.projectCandidates?.some((each) => offers(ask, each.projectId)));
}

/** 이 대화에서 이야기한 프로젝트이다. 가장 최근의 것이 먼저이다. */
export function talkedProjects(said: readonly Said[]): string[] {
  return [...new Set(said.toReversed().flatMap((line) => [...(line.projectId ? [line.projectId] : []), ...(line.readPieces ?? []).map((piece) => piece.projectId)]))];
}

export function projectOf(context: ListContextResult | null | undefined, projectId: string): Project | undefined {
  return context?.projects.find(({ project }) => project.id === projectId)?.project;
}

/** `stale` 은 다시 읽지 못한 앞의 목록이다. 그 뒤에 잠갔을 수 있다. */
export interface ContextSnapshot extends ListContextResult {
  readonly stale?: true;
  /** 탭이 없는 빌려준 쪽도 확인한다. 이름이나 조각을 탭에 더하지 않는다. */
  readonly pastAccess?: readonly Pick<Project, "id" | "locked">[];
}
/** null 은 맥락이 꺼졌거나 맥락을 모르는 Gateway 이다. undefined 는 아직 모르는 것이다: 읽기 전이거나 읽지 못했다. */
export type KnownContext = ContextSnapshot | null | undefined;

/** 그 프로젝트가 지금 풀려 있다고 알지 못한다. 잠금, 잊음, 꺼짐, 아직 읽지 못함이다. */
const mayBeLocked = (context: KnownContext, projectId: string): boolean => {
  // 조각에서 온 것은 id 의 끝 여덟 자이다 (`rules.rs` 의 `short_id`).
  if (!context || context.stale) return true;
  const known = context.pastAccess ?? context.projects.map(row => row.project);
  const named = known.filter(({ id }) => id === projectId || id.slice(-8) === projectId);
  return !named.length || named.some(p => p.locked);
};

/** 한 장의 부분, 조각, 결정의 `id` 이다. 보일 수 없는 프로젝트를 본 봇이 썼는가. 답으로 채우지 않았어도 글에는 적었을 수 있고, 봇은
 * 답을 풀어 쓰므로 글을 견주지 않는다. */
export const hidesText = (context: KnownContext, { pastProjects = {} }: WorkView, id: string): boolean =>
  (pastProjects[id] ?? []).some((projectId) => mayBeLocked(context, projectId));

/** 화면에 적을 프로젝트의 이름이다. 잠긴 프로젝트는 이름 대신 잠겼다고만 한다. 목록에 없으면 이름을 모른다. */
export function projectName(project: Project | undefined): string | null {
  return project ? project.locked ? t("akra.context.locked") : project.name : null;
}

/** 그 일의 폴더가 자리인 프로젝트이다. 그런 프로젝트가 하나뿐일 때만이다 (`give_back.rs` 의 `project_of` 와 같은 규칙). 일의
 * 저장소 id 와 이름은 GitHub 의 것이라 목록의 id, 이름과 견줄 수 없다. */
export function projectOfWork(context: ListContextResult | null, { repository }: Work): Project | undefined {
  if (!context || !repository?.workspace) return undefined;
  const here = context.projects.filter(({ project }) => project.places.some((place) => samePath(place.kind === "repository" ? place.workspace : place.path, repository.workspace)));
  return here.length === 1 ? here[0]!.project : undefined;
}

/** 일의 프로젝트 이름이다. 맥락이 꺼져 있다고 알면 일에 적힌 이름 그대로이고, 켜져 있으면 풀려 있다고 알거나 Gateway 가 새
 * 저장소라고 확인한 때만 그 이름이다. 새 저장소는 목록에 없어서 잠근 적이 없다. */
export function workProjectName(context: KnownContext, work: Work): string {
  if (context === null) return work.project;
  if (!context || context.stale) return t("akra.context.checkingProject");
  const project = projectOfWork(context, work);
  if (project) return project.locked ? t("akra.context.locked") : work.project;
  const folder = work.repository?.workspace;
  const isNew = !!folder && context.newFolders?.some((each) => samePath(each, folder));
  return isNew ? work.project : t("akra.context.unknownProject");
}

/** 앞뒤를 가리는 때이다. 말한 때를 모르면 읽은 때이다. */
export const pieceAt = ({ saidAt, seenAt }: Pick<Piece, "saidAt" | "seenAt">): number => saidAt ?? seenAt;

export function dayOf(ms: number, now = new Date()): string {
  const at = new Date(ms);
  return at.toLocaleDateString(locale(), { ...(at.getFullYear() !== now.getFullYear() && { year: "numeric" }), month: "long", day: "numeric" });
}

/** 한 글의 상한이다. Gateway 가 글자를 세는 방법과 같다: 이모지 하나는 한 글자이다. */
export const MAX_PIECE_CHARS = 200;
export const charCount = (text: string): number => [...text].length;

export type ContextFailure = Extract<Key, `akra.context.failed.${string}`>;
const FAILURES: Readonly<Record<string, ContextFailure>> = {
  [PROJECT_DISABLED]: "akra.context.failed.off",
  project_context_stale: "akra.context.failed.changed",
  project_context_ask_person: "akra.context.failed.ask",
  piece_missing: "akra.context.failed.missing",
  invalid_piece: "akra.context.failed.invalid",
  secret_in_text: "akra.context.failed.secret",
  hidden_names: "akra.context.failed.hidden",
};

/** 고치기, 고정, 지우기가 되지 않은 까닭이다. Gateway 의 글은 화면에 보이지 않는다. */
export function contextFailure(error: unknown): ContextFailure {
  // 답이 없었거나 저장하다 멈췄다. 바뀌었을 수도 있다.
  if (!(error instanceof JsonRpcError) || error.code === -32603) return "akra.context.failed.unknown";
  return FAILURES[error.message] ?? "akra.context.failed.refused";
}
