// 스레드에 나온 외부 문서이다 (plan 22). Gateway 가 스레드 기록에서 모델 없이 찾아 장부에 적은 것을 읽는다.
// 종류(`kind`)는 Gateway 의 인식기가 정한다. 여기서는 이름표만 붙인다. 모르는 종류는 종류 이름 그대로 보인다.
// "바뀜"도 Gateway 가 정한다: 이 스레드가 읽은 버전과 지금 버전이 다른 문서이다.
import { t } from "../../shared/i18n";
import type { GatewayRequest } from "./notionHub";

export const CONTEXT_THREAD_METHOD = "akra/context/thread";
/** 목록을 읽고, 확인한 지 오래된 문서의 지금 버전을 외부 서비스에 묻는다. 목록 조회보다 느리다. */
export const CONTEXT_REFRESH_METHOD = "akra/context/refresh";
/** 사용자가 바뀐 문서를 열었다. 지금 버전이 이 스레드의 읽은 버전이 된다. */
export const CONTEXT_MARK_READ_METHOD = "akra/context/markRead";

export interface ThreadDocument {
  kind: string;
  key: string;
  url: string;
  title: string;
  /** 처음 나온 곳이다: user, agent, tool. 모르면 빈 글이다. */
  source: string;
  firstSeenAt: string;
  /** 이 스레드가 읽은 뒤에 문서가 바뀌었다. */
  changed: boolean;
}

export type ThreadDocumentsState =
  | { phase: "idle" }
  | { phase: "loading"; threadId: string }
  | { phase: "loaded"; threadId: string; documents: ThreadDocument[]; /** 문서가 없을 때의 말이다. 찾은 범위가 다를 때 있다. */ empty?: string }
  | { phase: "failed"; threadId: string; message: string };

const KIND_LABELS: Record<string, string> = { notion: "Notion", jira: "Jira", github: "GitHub", linear: "Linear" };
const SOURCE_LABELS: Record<string, string> = { user: t("work.user"), agent: "AI", tool: t("conversation.verbTool") };

export function kindLabel(kind: string): string {
  return KIND_LABELS[kind] ?? kind;
}

export function sourceLabel(source: string): string {
  return SOURCE_LABELS[source] ?? source;
}

function text(value: unknown): string | undefined {
  return typeof value === "string" && value ? value : undefined;
}

/** Gateway 응답을 읽는다. 주소가 https 가 아니거나 필드가 빠진 항목은 뺀다. */
export function documentsFrom(result: unknown): ThreadDocument[] {
  const resources = (result as { resources?: unknown } | null)?.resources;
  if (!Array.isArray(resources)) throw new Error(t("work.documentsFormat"));
  return resources.flatMap((entry) => {
    const item = (entry ?? {}) as Record<string, unknown>;
    const kind = text(item.kind);
    const key = text(item.key);
    const url = text(item.url);
    if (!kind || !key || !url?.startsWith("https://")) return [];
    return [{ kind, key, url, title: text(item.title) ?? url, source: text(item.source) ?? "", firstSeenAt: text(item.firstSeenAt) ?? "", changed: item.changed === true }];
  });
}

/** Claude Code 가 대화에 적은 PR 이다. 최근 것이 앞이다: 한 대화에 PR 이 100개 넘게 있을 수 있다. 옛 host 는 주지 않는다. */
export function pullRequestDocuments(thread: unknown): ThreadDocument[] | null {
  const urls = (thread as { akraPullRequests?: unknown } | null)?.akraPullRequests;
  if (!Array.isArray(urls)) return null;
  return urls.flatMap((url): ThreadDocument[] => {
    const [, repository, number] = /^https:\/\/[^/\s]+\/([\w.-]+\/[\w.-]+)\/pull\/(\d+)$/.exec(String(url)) ?? [];
    return repository ? [{ kind: "github", key: url, url, title: `${repository} PR #${number}`, source: "", firstSeenAt: "", changed: false }] : [];
  }).reverse();
}

export function changedCount(documents: ThreadDocument[]): number {
  return documents.filter((document) => document.changed).length;
}

export async function fetchThreadDocuments(request: GatewayRequest, threadId: string): Promise<ThreadDocument[]> {
  return documentsFrom(await request(CONTEXT_THREAD_METHOD, { threadId }));
}

export async function refreshThreadDocuments(request: GatewayRequest, threadId: string): Promise<ThreadDocument[]> {
  return documentsFrom(await request(CONTEXT_REFRESH_METHOD, { threadId }));
}

export async function markThreadDocumentRead(request: GatewayRequest, threadId: string, document: ThreadDocument): Promise<ThreadDocument[]> {
  return documentsFrom(await request(CONTEXT_MARK_READ_METHOD, { threadId, kind: document.kind, key: document.key }));
}

/** 종류별로 묶는다. 종류와 문서 모두 처음 나온 순서를 지킨다. */
export function groupByKind(documents: ThreadDocument[]): { kind: string; documents: ThreadDocument[] }[] {
  const groups: { kind: string; documents: ThreadDocument[] }[] = [];
  for (const document of documents) {
    const group = groups.find((candidate) => candidate.kind === document.kind);
    if (group) group.documents.push(document);
    else groups.push({ kind: document.kind, documents: [document] });
  }
  return groups;
}
