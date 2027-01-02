// 사이드바와 현황판이 스레드 옆에 그리는 상태이다. 저장소의 값에서 계산한다.
import { t } from "../../shared/i18n";
import { asksPermission } from "../conversation/approvals";
import { turnRuns } from "../session/claudeTerminals";
import type { DesktopState, WorkspaceFolder, WorkspaceThread } from "../session/desktopStore";

export type ThreadMark = "approval" | "question" | "running" | "failed" | "unread" | "idle";

export type ThreadMarkSource = Pick<DesktopState, "activeThreadIds" | "unreadThreadIds" | "pendingApprovals"> & Partial<Pick<DesktopState, "elsewhereThreadIds" | "askThreadIds" | "questionIds" | "terminals">>;

/** 모델이 물었고 아직 답하지 않았다. */
export function asksPerson(threadId: string, source: ThreadMarkSource): boolean {
  return !!source.askThreadIds?.includes(threadId) || !!source.questionIds?.[threadId]?.length
    || source.pendingApprovals.some((approval) => approval.threadId === threadId && !asksPermission(approval));
}

/** 사용자가 먼저 봐야 하는 것이 앞이다: 승인 대기, 모델의 물음, 진행 중, 실패, 읽지 않음. */
export function threadMark(thread: WorkspaceThread, source: ThreadMarkSource): ThreadMark {
  if (source.pendingApprovals.some((approval) => approval.threadId === thread.id && asksPermission(approval))) return "approval";
  if (asksPerson(thread.id, source)) return "question";
  if (archiveBlocked(thread.id, source)) return "running";
  const terminal = source.terminals?.[thread.id];
  if (turnRuns(terminal)) return terminal;
  if (thread.failed) return "failed";
  if (source.unreadThreadIds.includes(thread.id)) return "unread";
  return "idle";
}

/** 보관은 표시 상태가 아니라 진행 중인 턴으로 막는다. 승인을 기다리는 턴도, 다른 앱이 돌리는 턴도 진행 중이다. */
export function archiveBlocked(threadId: string, source: Pick<ThreadMarkSource, "activeThreadIds" | "elsewhereThreadIds">): boolean {
  return source.activeThreadIds.includes(threadId) || !!source.elsewhereThreadIds?.includes(threadId);
}

/** 격리 공간의 폴더 이름은 해시이다. 저장소의 이름은 그 위의 `projects/<이름>-<해시>` 에 있다 (docs/reference/conversation-workspace.md). 같은 경로에 저장소를 다시 만들었으면 해시가 둘이다. */
const ISOLATED_SPACE = /^(.*[\\/]projects[\\/]([^\\/]+?)-(?:[0-9a-f]{32}|[0-9a-f]{12})(?:-[0-9a-f]{32})?)[\\/]runtime[\\/]conversation-workspaces[\\/][0-9a-f]{64}[\\/]?$/;

export function isIsolatedSpace(cwd: string): boolean {
  return ISOLATED_SPACE.test(cwd);
}

/** Codex 앱은 프로젝트를 고르지 않은 대화마다 `문서/Codex/<날짜>/<첫 글>` 폴더를 만든다. 앞부분이 그 폴더들이 모인 곳이다. */
const PROJECTLESS = /^(.*[\\/]Codex)[\\/]\d{4}-\d\d-\d\d[\\/][^\\/]+[\\/]?$/;

export function isProjectless(cwd: string): boolean {
  return PROJECTLESS.test(cwd);
}

export function folderName(cwd: string): string {
  if (isProjectless(cwd)) return t("common.noProject");
  return ISOLATED_SPACE.exec(cwd)?.[2] ?? cwd.split(/[\\/]/).filter(Boolean).at(-1) ?? cwd;
}

/**
 * 이름이 같은 다른 폴더가 있는 폴더와, 그것을 구별하는 위 폴더이다. 위 폴더의 이름도 같으면 달라질 때까지 그 위를 붙인다.
 * 격리 공간과 프로젝트 없는 대화의 이름은 폴더의 이름이 아니므로 세지 않는다.
 */
export function folderParents(cwds: readonly string[]): ReadonlyMap<string, string> {
  const paths = cwds.filter((cwd) => !isProjectless(cwd) && !isIsolatedSpace(cwd)).map((cwd) => {
    const parts = cwd.split(/[\\/]/).filter(Boolean);
    // Windows 는 대소문자가 다른 경로도 같은 폴더이다. 공유 폴더(`\\\\nas\\share`)도 그렇다.
    return { cwd, parts, key: /^([a-z]:|\\\\)/i.test(cwd) ? parts.map((part) => part.toLowerCase()) : parts };
  });
  const parents = new Map<string, string>();
  for (const { cwd, parts, key } of paths) {
    const others = paths.filter((other) => other.key.at(-1) === key.at(-1) && other.key.join("/") !== key.join("/"));
    if (others.length === 0) continue;
    const tail = (names: readonly string[], depth: number) => names.slice(-1 - depth).join("/");
    let depth = 1;
    while (depth < parts.length - 1 && others.some((other) => tail(other.key, depth) === tail(key, depth))) depth += 1;
    parents.set(cwd, parts.slice(-1 - depth, -1).join("/") || "/");
  }
  return parents;
}

/** 목록에 쓰는 폴더 이름이다. 이름이 겹치는 폴더에는 위 폴더를 붙인다: `app (work)`. */
export function placeName(cwd: string, parents: ReadonlyMap<string, string>): string {
  const parent = parents.get(cwd);
  return parent ? `${folderName(cwd)} (${parent})` : folderName(cwd);
}

/** 격리 공간의 브랜치 이름도 해시이다. 사용자가 바꾼 이름은 그대로 쓴다. */
export function branchLabel(branch: string): string {
  return /^akra-conversation\/[0-9a-f]{64}$/.test(branch) ? t("common.isolatedSpace") : branch;
}

/** Gateway 가 저장소 폴더의 이름으로 만드는 이름표이다 (`workspace_paths.rs` 의 `repository_namespace_base`). 한글처럼 쓸 글자가 없으면 `repository` 이다. */
const repositoryLabel = (name: string) => name.replace(/\.git$/, "").replace(/[^A-Za-z0-9._]+/g, "-").replace(/^-/, "").slice(0, 48).replace(/-$/, "").toLowerCase() || "repository";

export interface ProjectSection {
  id: string;
  /** 제목이 쓰는 폴더이다. */
  cwd: string;
  /** "새 스레드" 가 쓰는 폴더이다. 저장소의 폴더를 모르면 null 이다: 남의 격리 공간에서 시작하지 않는다. */
  startCwd: string | null;
  /** 이 묶음에 든 작업 폴더이다. */
  members: readonly string[];
}

/** 사이드바의 프로젝트 묶음이다. 격리 공간의 대화는 이름과 원격 주소가 모두 같은 저장소의 폴더에, 프로젝트 없는 대화는 한 묶음에 넣는다. 차례는 `folders` 를 따른다. */
export function projectSections(folders: readonly WorkspaceFolder[]): ProjectSection[] {
  const origins = ({ threads }: WorkspaceFolder) => threads.flatMap(({ origin }) => origin ?? []);
  const home = (folder: WorkspaceFolder): string => {
    const { cwd } = folder;
    const chats = PROJECTLESS.exec(cwd)?.[1];
    // 그 위의 폴더에서 직접 연 스레드와 섞이지 않게 경로가 아닌 이름을 쓴다.
    if (chats) return `projectless:${chats}`;
    const [, project, name] = ISOLATED_SPACE.exec(cwd) ?? [];
    if (!project || !name) return cwd;
    // shortcut: 원격 주소가 없거나 같은 저장소의 폴더가 둘이면 고르지 않고 따로 묶는다. Gateway 가 목록에 저장소 경로를 주면 그것을 쓴다.
    const known = origins(folder);
    const same = folders.filter((other) => !isIsolatedSpace(other.cwd) && repositoryLabel(folderName(other.cwd)) === name.toLowerCase()
      && origins(other).some((origin) => known.includes(origin)));
    return same.length === 1 ? same[0]!.cwd : project;
  };
  const sections = new Map<string, string[]>();
  for (const folder of folders) {
    const id = home(folder);
    sections.set(id, [...(sections.get(id) ?? []), folder.cwd]);
  }
  return [...sections].map(([id, members]) => {
    const cwd = members.includes(id) ? id : members[0]!;
    return { id, members, cwd, startCwd: cwd === id ? cwd : null };
  });
}

export interface ListedThread extends WorkspaceThread {
  cwd: string;
}

/** 모든 폴더의 스레드를 최근 순서로 놓는다. */
export function allThreads(folders: readonly WorkspaceFolder[]): ListedThread[] {
  return folders.flatMap((folder) => folder.threads.map((thread) => ({ ...thread, cwd: folder.cwd }))).sort((left, right) => right.updatedAt - left.updatedAt);
}

/** 폴더의 스레드 둘 이상이 쓰는 가장 흔한 브랜치이다. 줄마다 되풀이하지 않는다. 없으면 null 이다. */
export function usualBranch(threads: readonly WorkspaceThread[]): string | null {
  const counts = new Map<string, number>();
  for (const { branch } of threads) if (branch) counts.set(branch, (counts.get(branch) ?? 0) + 1);
  const [name, count] = [...counts].reduce((most, next) => (next[1] > most[1] ? next : most), ["", 1]);
  return count > 1 ? name : null;
}

const MINUTE = 60;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** `order` 의 차례로 놓는 비교이다. 거기에 없는 것은 뒤에 둔다. 포인터가 목록 위에 있는 동안 줄의 순서를 지킬 때 쓴다. */
export function inOrder<T>(order: readonly string[], key: (item: T) => string): (left: T, right: T) => number {
  const places = new Map(order.map((id, index) => [id, index]));
  const place = (item: T) => places.get(key(item)) ?? order.length;
  return (left, right) => place(left) - place(right);
}

const ageSeconds = (updatedAtSeconds: number, nowMs: number) => Math.max(0, Math.floor(nowMs / 1000) - updatedAtSeconds);

/** 1분이 지나지 않았다. `relativeAge` 가 "방금" 이라서 뒤에 "전" 을 붙이지 않는다. */
export const isJustNow = (updatedAtSeconds: number, nowMs: number) => ageSeconds(updatedAtSeconds, nowMs) < MINUTE;

/** `updatedAt`(Unix 초)에서 지금까지 지난 시간을 짧게 쓴다. */
export function relativeAge(updatedAtSeconds: number, nowMs: number): string {
  const seconds = ageSeconds(updatedAtSeconds, nowMs);
  if (isJustNow(updatedAtSeconds, nowMs)) return t("common.ageNow");
  if (seconds < HOUR) return t("common.ageMinutes", { minutes: Math.floor(seconds / MINUTE) });
  if (seconds < DAY) return t("common.ageHours", { hours: Math.floor(seconds / HOUR) });
  return t("common.ageDays", { days: Math.floor(seconds / DAY) });
}

/** 여러 개 고르기에서 누른 뒤에 고른 것이다. `order` 는 화면에 보이는 순서이고 `anchor` 는 Shift 로 고를 때의 처음이다. */
export function nextChoice(chosen: ReadonlySet<string>, id: string, keys: { mod: boolean; shift: boolean }, order: readonly string[], anchor: string | null): Set<string> {
  if (keys.shift) {
    const to = order.indexOf(id);
    const from = anchor === null || !order.includes(anchor) ? to : order.indexOf(anchor);
    return new Set([...(keys.mod ? chosen : []), ...order.slice(Math.min(from, to), Math.max(from, to) + 1)]);
  }
  const next = new Set(chosen);
  if (!next.delete(id)) next.add(id);
  return next;
}
