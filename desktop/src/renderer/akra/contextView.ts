// 맥락 화면이 보이는 것을 정하는 순수 함수이다. 화면 모듈을 가져오지 않는다 (node 시험용).
import type { Said, Work } from "../../shared/akraWork";
import { locale, t, type Key } from "../../shared/i18n";
import { PROJECT_DISABLED, TALK_PROVIDERS, type ListContextResult, type Project, type TalkProvider } from "../../shared/projectContext";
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
const picked = (said: readonly Said[], ask: Said) => after(said, ask).some((line) => offers(ask, line.projectId));

/** 아직 답을 기다리는 물음인가. 뒤에 고른 말이 있거나 더 새 물음이 같은 후보를 보이면 끝난 물음이다. */
export function canPick(said: readonly Said[], ask: Said): boolean {
  return !picked(said, ask) && !after(said, ask).some((line) => line.projectCandidates?.some((each) => offers(ask, each.projectId)));
}

/**
 * 그 단추가 어느 물음의 답인지 Gateway 가 알 수 없는가. 고른 말에는 물음의 번호가 없다. 그래서 Gateway (`ask_of`) 는 같은
 * 폴더에서 그 후보를 보이고 아직 고르지 않은 물음이 둘 이상이면 받지 않는다. 글로 답한 물음도 고르지 않은 물음이다.
 */
export function isUnclearPick(said: readonly Said[], ask: Said, projectId: string): boolean {
  return said.some((line) => line.number < ask.number && line.workspace === ask.workspace && offers(line, projectId) && !picked(said, line));
}

/** 이 대화에서 이야기한 프로젝트이다. 가장 최근의 것이 먼저이다. */
export function talkedProjects(said: readonly Said[]): string[] {
  return [...new Set(said.toReversed().flatMap((line) => [...(line.projectId ? [line.projectId] : []), ...(line.readPieces ?? []).map((piece) => piece.projectId)]))];
}

export function projectOf(context: ListContextResult | null, projectId: string): Project | undefined {
  return context?.projects.find(({ project }) => project.id === projectId)?.project;
}

/** 화면에 적을 프로젝트의 이름이다. 잠긴 프로젝트는 이름 대신 잠겼다고만 한다. 목록에 없으면 이름을 모른다. */
export function projectName(project: Project | undefined): string | null {
  return project ? project.locked ? t("akra.context.locked") : project.name : null;
}

/** 그 일의 저장소를 가진 프로젝트이다. */
export function projectOfWork(context: ListContextResult | null, { repository, project: name }: Work): Project | undefined {
  const all = context?.projects.map(({ project }) => project) ?? [];
  return all.find((project) => project.places.some((place) => place.kind === "repository" && place.repositoryId === repository?.id)) ?? all.find((project) => project.name === name);
}

/** 일의 프로젝트 이름이다. 맥락을 켜지 않았으면 일에 적힌 이름 그대로이다. */
export function workProjectName(context: ListContextResult | null, work: Work): string {
  return projectOfWork(context, work)?.locked ? t("akra.context.locked") : work.project;
}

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
};

/** 고치기, 고정, 지우기가 되지 않은 까닭이다. Gateway 의 글은 화면에 보이지 않는다. */
export function contextFailure(error: unknown): ContextFailure {
  // 답이 없었거나 저장하다 멈췄다. 바뀌었을 수도 있다.
  if (!(error instanceof JsonRpcError) || error.code === -32603) return "akra.context.failed.unknown";
  return FAILURES[error.message] ?? "akra.context.failed.refused";
}
