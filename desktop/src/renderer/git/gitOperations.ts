// git 작업의 자료이다 (plan 27 G3). Gateway 의 작업 엔진이 계획을 만들고, 기대 상태를 다시 본 뒤 실행하고, 일지에
// 적고, 되돌린다. 여기서는 요청을 보내고, 답을 읽고, 화면에 쓸 글을 만든다. git 을 직접 부르지 않는다.
import { t } from "../../shared/i18n";
import type { GatewayRequest } from "../work/notionHub";
import { type GitRef, type GitWorktree, samePath, shortSha } from "./gitGraph";

export const GIT_PLAN_METHOD = "akra/git/plan";
export const GIT_EXECUTE_METHOD = "akra/git/execute";
export const GIT_OPERATIONS_METHOD = "akra/git/operations";
export const GIT_UNDO_METHOD = "akra/git/undo";
/** Gateway 가 한 번에 다시 적용하는 커밋의 최댓값이다. */
export const PICK_LIMIT = 32;

/** 작업 하나이다. 커밋은 전체 sha 이다. */
export interface GroupDestination { readonly url:string; readonly branch:string; readonly sha:string }
export function groupDestination(value:unknown):GroupDestination|undefined {if(!value || typeof value!=="object" || !("url" in value) || !("branch" in value) || !("sha" in value) || typeof value.url!=="string" || typeof value.branch!=="string" || typeof value.sha!=="string")return undefined;return {url:value.url,branch:value.branch,sha:value.sha};}
export type GitOperation =
  | {kind:"realign";base:string;commits:readonly string[];publish?:GroupDestination}
  | { kind: "rebase"; base: string; commits: readonly string[] }
  | { kind: "merge"; source: string }
  | { kind: "stash_save" }
  | { kind: "stash_apply"; source: string }
  | { kind: "cherry_pick"; commits: readonly string[] }
  | { kind: "reset"; target: string }
  | { kind: "move_branch"; branch: string; target: string }
  | { kind: "checkout_branch"; branch: string }
  | { kind: "checkout_commit"; target: string };

interface GitHeadPosition {
  commit: string;
  /** 브랜치 없이 체크아웃한 자리는 `null` 이다. */
  branch: string | null;
}

interface GitOperationImpact {
  /** 브랜치에서 빠지는 커밋 수이다. */
  dropped: number;
  /** 빠지는 커밋 가운데 다른 브랜치와 태그가 닿지 못하는 수이다. 백업 ref 만 이 커밋을 지킨다. */
  unreachable: number;
  /** 브랜치에 새로 들어오는 커밋 수이다. */
  gained: number;
}

export interface GitOperationBlocker {
  code: string;
  /** Gateway 가 쓴 영어 한 문장이다. 모르는 `code` 일 때 보인다. */
  message: string;
}

export interface GitOperationPlan {
  pickLines?: readonly string[];
  operation: GitOperation;
  /** 계획을 만들 때 본 상태이다. 내용을 보지 않고 실행 요청에 그대로 돌려보낸다. */
  expectation: unknown;
  branch: string | null;
  before: GitHeadPosition | null;
  after: GitHeadPosition | null;
  impact: GitOperationImpact | null;
  /** 비어 있어야 실행할 수 있다. */
  blockers: GitOperationBlocker[];
}

type GitOperationStatus = "started" | "paused" | "aborted" | "done" | "failed";

export interface GitOperationRecord {
  opId: string;
  operation: GitOperation;
  /** 작업을 실행한 폴더이다. reset 과 체크아웃은 이 작업 트리의 HEAD 를 바꿨다. */
  worktree: string;
  before: GitHeadPosition;
  after: GitHeadPosition;
  backupRef: string | null;
  status: GitOperationStatus;
  /** Unix 초이다. */
  startedAt: number;
  error: string | null;
  /** 이 작업이 되돌린 작업의 id 이다. */
  undoOf: string | null;
  /** 이 작업을 되돌린 작업의 id 이다. */
  undoneBy: string | null;
}

export type GitOperationOutcome =
  | { status: "done"; record: GitOperationRecord }
  | { status: "paused"; record: GitOperationRecord }
  | { status: "failed"; record: GitOperationRecord }
  | { status: "stale"; plan: GitOperationPlan }
  | { status: "refused"; message: string };

function text(value: unknown): string | null {
  return typeof value === "string" && value ? value : null;
}

function count(value: unknown): number {
  return typeof value === "number" && Number.isInteger(value) && value >= 0 ? value : 0;
}

function operationFrom(value: unknown): GitOperation | null {
  const item = (value ?? {}) as Record<string, unknown>;
  const target = text(item.target);
  const branch = text(item.branch);
  if(item.kind==="realign" && typeof item.base==="string" && Array.isArray(item.commits) && item.commits.every((c):c is string=>typeof c==="string")){ const publish=groupDestination(item.publish);return {kind:"realign",base:item.base,commits:item.commits,...(publish?{publish}:{})};}
  if (item.kind === "rebase" && typeof item.base === "string" && Array.isArray(item.commits) &&
    item.commits.every((commit): commit is string => typeof commit === "string")) {
    return { kind: "rebase", base: item.base, commits: item.commits };
  }
  if (item.kind === "merge" && typeof item.source === "string") return { kind: "merge", source: item.source };
  if (item.kind === "stash_save") return { kind: "stash_save" };
  if (item.kind === "stash_apply" && typeof item.source === "string") return { kind: "stash_apply", source: item.source };
  if (item.kind === "cherry_pick" && Array.isArray(item.commits) && item.commits.every((c): c is string => typeof c === "string")) return { kind: "cherry_pick", commits: item.commits };
  if (item.kind === "reset" && target) return { kind: "reset", target };
  if (item.kind === "move_branch" && branch && target) return { kind: "move_branch", branch, target };
  if (item.kind === "checkout_branch" && branch) return { kind: "checkout_branch", branch };
  if (item.kind === "checkout_commit" && target) return { kind: "checkout_commit", target };
  return null;
}

function positionFrom(value: unknown): GitHeadPosition | null {
  const item = (value ?? {}) as Record<string, unknown>;
  const commit = text(item.commit);
  return commit ? { commit, branch: text(item.branch) } : null;
}

/** Gateway 의 계획을 읽는다. 작업이나 막는 이유의 목록을 읽지 못하면 오류이다. */
export function planFrom(result: unknown): GitOperationPlan {
  const plan = (result ?? {}) as Record<string, unknown>;
  const operation = operationFrom(plan.operation);
  if (!operation || !Array.isArray(plan.blockers)) throw new Error(t("git.planFormat"));
  const impact = plan.impact as Record<string, unknown> | null | undefined;
  return {
    operation,
    ...((operation.kind === "cherry_pick" || operation.kind === "realign" || operation.kind === "rebase" || operation.kind === "merge") ?
      { pickLines: readPickPreviews(plan.picks ?? []) } : {}),
    expectation: plan.expectation ?? null,
    branch: text(plan.branch),
    before: positionFrom(plan.before),
    after: positionFrom(plan.after),
    impact: impact ? { dropped: count(impact.dropped), unreachable: count(impact.unreachable), gained: count(impact.gained) } : null,
    blockers: plan.blockers.flatMap((entry) => {
      const blocker = (entry ?? {}) as Record<string, unknown>;
      const code = text(blocker.code);
      return code ? [{ code, message: text(blocker.message) ?? "" }] : [];
    }),
  };
}

function readPickPreviews(value: unknown): string[] {
  if (!Array.isArray(value)) throw new Error(t("git.previewUnreadable"));
  return value.map((p) => {
    if (typeof p?.commit !== "string") throw new Error(t("git.shaMissing"));
    const sha = shortSha(p.commit);
    switch (p.prediction?.status) {
      case "clean": return t("git.pickClean", { sha });
      case "already_applied": return t("git.pickApplied", { sha });
      case "conflict": return t("git.pickConflict", { sha, files: p.prediction.paths.join(", ") });
      case "after_conflict": return t("git.pickAfter", { sha });
      default: throw new Error(t("git.previewUnknown"));
    }
  });
}

const STATUSES: readonly GitOperationStatus[] = ["started", "paused", "aborted", "done", "failed"];

/** 일지의 기록 하나를 읽는다. 읽지 못한 기록은 `null` 이다. */
export function recordFrom(value: unknown): GitOperationRecord | null {
  const item = (value ?? {}) as Record<string, unknown>;
  const opId = text(item.opId);
  const operation = operationFrom(item.operation);
  const before = positionFrom(item.before);
  const after = positionFrom(item.after);
  const status = STATUSES.find((candidate) => candidate === item.status);
  if (!opId || !operation || !before || !after || !status) return null;
  return { opId, operation, worktree: text(item.worktree) ?? "", before, after, backupRef: text(item.backupRef), status, startedAt: count(item.startedAt), error: text(item.error), undoOf: text(item.undoOf), undoneBy: text(item.undoneBy) };
}

/** 실행이나 되돌리기의 답을 읽는다. */
export function outcomeFrom(result: unknown): GitOperationOutcome {
  const outcome = (result ?? {}) as Record<string, unknown>;
  if (outcome.status === "stale") return { status: "stale", plan: planFrom(outcome.plan) };
  if (outcome.status === "refused") return { status: "refused", message: text(outcome.message) ?? "" };
  const record = recordFrom(outcome.record);
  if ((outcome.status === "done" || outcome.status === "paused" || outcome.status === "failed") && record) return { status: outcome.status, record };
  throw new Error(t("git.resultFormat"));
}

export async function fetchPlan(request: GatewayRequest, cwd: string, operation: GitOperation): Promise<GitOperationPlan> {
  return planFrom(await request(GIT_PLAN_METHOD, { cwd, operation }));
}

/** 계획을 실행한다. Gateway 는 계획의 기대 상태가 지금 상태와 같을 때만 실행한다. */
export async function executePlan(request: GatewayRequest, cwd: string, plan: GitOperationPlan): Promise<GitOperationOutcome> {
  return outcomeFrom(await request(GIT_EXECUTE_METHOD, { cwd, operation: plan.operation, expectation: plan.expectation }));
}

/** 일지의 최근 작업들이다. 새 것이 앞이다. */
export async function fetchOperations(request: GatewayRequest, cwd: string): Promise<GitOperationRecord[]> {
  const result = (await request(GIT_OPERATIONS_METHOD, { cwd })) as Record<string, unknown> | null;
  return Array.isArray(result?.operations) ? result.operations.flatMap((entry) => recordFrom(entry) ?? []) : [];
}

export async function undoOperation(request: GatewayRequest, cwd: string, opId: string): Promise<GitOperationOutcome> {
  return outcomeFrom(await request(GIT_UNDO_METHOD, { cwd, opId }));
}

/**
 * 되돌리기 단추를 보일 기록이다. 일지는 저장소의 모든 작업 트리가 함께 쓴다. reset 과 체크아웃은 그 작업을 한 작업
 * 트리(`cwd` 와 같은 폴더)에서만 되돌린다. 브랜치 이동은 어느 작업 트리에서나 되돌린다. 저장소가 그 뒤에 바뀌었는지는
 * Gateway 가 본다.
 */
export function canUndo(record: GitOperationRecord, cwd: string): boolean {
  if (record.operation.kind === "stash_save" || record.operation.kind === "stash_apply") return false;
  const here = record.operation.kind === "move_branch" || samePath(record.worktree, cwd);
  return here && record.status === "done" && record.undoneBy === null && record.undoOf === null;
}

/** 고른 커밋에서 할 수 있는 작업들이다. */
export interface CommitActions {
  /** 현재 브랜치를 이 커밋으로 옮긴다. 현재 브랜치가 없거나 이미 이 커밋이면 `null` 이다. */
  reset: { operation: GitOperation; branch: string } | null;
  /** 이 커밋에 있는 로컬 브랜치의 체크아웃이다. 지금 체크아웃한 브랜치는 뺀다. */
  checkoutBranches: { operation: GitOperation; branch: string }[];
  /** 이 커밋을 브랜치 없이 체크아웃한다. 이미 그 자리이면 `null` 이다. */
  checkoutCommit: GitOperation | null;
  /** 이 커밋으로 옮길 수 있는 브랜치들이다. 어느 작업 트리도 체크아웃하지 않았고 다른 커밋에 있다. */
  movableBranches: string[];
}

/** 병렬 작업 슬롯의 브랜치이다. 작업 엔진이 고치지 않는다. */
function isAgentBranch(name: string): boolean {
  return name.startsWith("akra-agent/");
}

export function commitActions(commit: string, refs: readonly GitRef[], head: string | null, worktrees: readonly GitWorktree[]): CommitActions {
  const locals = refs.filter((ref) => ref.kind === "local_branch" && !isAgentBranch(ref.name));
  const current = refs.find((ref) => ref.kind === "local_branch" && ref.head) ?? null;
  const checkedOut = new Set(worktrees.flatMap((worktree) => (worktree.branch ? [worktree.branch] : [])));
  const currentIsAgent = current !== null && isAgentBranch(current.name);
  return {
    reset: current && !currentIsAgent && head !== commit ? { operation: { kind: "reset", target: commit }, branch: current.name } : null,
    checkoutBranches: currentIsAgent ? [] : locals.filter((ref) => ref.target === commit && !ref.head && !checkedOut.has(ref.name)).map((ref) => ({ operation: { kind: "checkout_branch", branch: ref.name }, branch: ref.name })),
    checkoutCommit: currentIsAgent || (current === null && head === commit) ? null : { kind: "checkout_commit", target: commit },
    movableBranches: locals.filter((ref) => ref.target !== commit && !ref.head && !checkedOut.has(ref.name)).map((ref) => ref.name),
  };
}

/** 작업을 한 줄로 쓴다: "작업: 무엇 → 어디". 이름 뒤에 조사를 붙이지 않는다. 이름의 끝 글자를 알 수 없다. */
export function operationTitle(operation: GitOperation, branch: string | null): string {
  const current = branch ?? t("git.currentBranch");
  switch (operation.kind) {
    case "realign": return t("git.titleRealign", { branch: current, sha: shortSha(operation.base) });
    case "rebase": return `rebase: ${current} → ${shortSha(operation.base)}`;
    case "merge": return `merge: ${shortSha(operation.source)} → ${current}`;
    case "stash_save": return t("git.titleSaveStash");
    case "stash_apply": return t("git.titleApplyStash", { sha: shortSha(operation.source) });
    case "cherry_pick": return t("git.titlePick", { count: operation.commits.length });
    case "reset":
      return `reset: ${current} → ${shortSha(operation.target)}`;
    case "move_branch":
      return t("git.titleMove", { branch: operation.branch, sha: shortSha(operation.target) });
    case "checkout_branch":
      return t("git.checkoutNamed", { branch: operation.branch });
    case "checkout_commit":
      return t("git.titleDetach", { sha: shortSha(operation.target) });
  }
}

/** 이미 push 한 커밋인지이다. 모르면 `null` 이다. */
type IsPushed = (commit: string) => boolean | null;

/**
 * 사람이 고른 때와 자리가 달라져서 이 계획을 쓰면 안 되는 까닭이다. 다른 브랜치가 되었으면 제목과 고른 커밋이 틀린다. 옮기기는 브랜치에 커밋이
 * 늘어도 닫는다: 고른 커밋의 목록에 새 커밋이 없어서 그 커밋이 빠진다. 그 밖에는 `null` 이다.
 */
export function movedAway(seen: { commit: string | null; branch: string | null }, plan: GitOperationPlan): string | null {
  if (!plan.before) return null;
  const { commit } = plan.before;
  if (plan.branch !== seen.branch) return t("git.branchMoved", { from: seen.branch ?? t("git.noBranch"), to: plan.branch ?? t("git.noBranch") });
  return commit !== seen.commit && (plan.operation.kind === "realign" || plan.operation.kind === "rebase") ? t("git.commitsMoved") : null;
}

/**
 * 옮기기(realign)의 계획이다. Gateway 의 영향은 브랜치를 새 자리로 옮긴 때의 수이다. 그 커밋들은 뒤에 다시 만들어지므로 "빠진다" 고만
 * 하지 않는다. 다시 만들지 않는 커밋이 있으면 그것을 말한다.
 */
function realignSummary(plan: GitOperationPlan, { base, commits, publish }: Extract<GitOperation, { kind: "realign" }>, isPushed: IsPushed): string[] {
  const clean = new Set(commits.map((commit) => t("git.pickClean", { sha: shortSha(commit) })));
  const dropped = plan.impact?.dropped ?? 0, trouble = (plan.pickLines ?? []).filter((line) => !clean.has(line));
  const rewritten = commits.filter((commit) => isPushed(commit) === true).length, unsure = commits.filter((commit) => isPushed(commit) === null).length;
  const branch = plan.branch ?? "HEAD";
  return [
    commits.length > 0 ? t("git.realignPlan", { branch, dropped, count: commits.length, sha: shortSha(base) }) : t("git.movesTo", { branch, sha: shortSha(base) }),
    ...(dropped > commits.length ? [t("git.notRemade")] : []),
    ...(trouble.length > 0 ? trouble : commits.length > 0 ? [t("git.noConflicts")] : []),
    ...(rewritten > 0 ? [t("git.pushedChange", { count: rewritten })] : []),
    ...(unsure > 0 ? [t("git.pushedMaybe", { count: unsure })] : []),
    publish ? t("git.publishPlan", { url: publish.url, branch: publish.branch, sha: shortSha(publish.sha) }) : t("git.remoteUnchanged"),
    t("git.backupKept"),
  ];
}

/** 계획의 영향을 문장들로 쓴다. 브랜치를 옮기지 않는 작업은 자리의 변화만 쓴다. */
export function planSummary(plan: GitOperationPlan, isPushed: IsPushed = () => false): string[] {
  if (plan.operation.kind === "realign") return realignSummary(plan, plan.operation, isPushed);
  const lines: string[] = [...(plan.pickLines ?? [])];
  // 결과를 아직 모르는 작업도 어느 브랜치에 하는지는 말한다.
  if (plan.before && !plan.after) lines.push(t("git.planPlace", { branch: plan.branch ?? "HEAD", sha: shortSha(plan.before.commit) }));
  // stash 는 브랜치를 옮기지 않는다.
  if (plan.before && plan.after && plan.operation.kind !== "stash_save" && plan.operation.kind !== "stash_apply") {
    const place = (position: GitHeadPosition) => (plan.branch === null && position.branch ? `${position.branch} (${shortSha(position.commit)})` : shortSha(position.commit));
    lines.push(`${plan.branch ?? "HEAD"}: ${place(plan.before)} → ${place(plan.after)}`);
  }
  if (plan.impact) {
    const { dropped, unreachable, gained } = plan.impact;
    if (dropped > 0) {
      lines.push(t("git.dropped", { count: dropped }));
      lines.push(unreachable > 0 ? t("git.unreachable", { count: unreachable }) : t("git.reachable"));
    }
    if (gained > 0) lines.push(t("git.gained", { count: gained }));
  }
  if (plan.operation.kind === "reset") lines.push(t("git.resetFiles"));
  if (plan.operation.kind === "merge") lines.push(t("git.mergeBackup"));
  if (plan.operation.kind === "stash_save") lines.push(t("git.stashKeeps"));
  if (plan.operation.kind === "stash_apply") lines.push(t("git.stashRestores"));
  if (plan.operation.kind === "move_branch") lines.push(t("git.filesUnchanged"));
  if (plan.operation.kind === "checkout_commit") lines.push(t("git.detachedPlan"));
  return lines;
}

const BLOCKER_TEXT: Record<string, string> = {
  not_repository: t("git.blockedNotRepository"),
  no_commits: t("git.noCommits"),
  execution_config: t("git.blockedConfig"),
  operation_in_progress: t("git.blockedOperation"),
  unknown_commit: t("git.blockedCommit"),
  unknown_branch: t("git.blockedBranch"),
  detached_head: t("git.blockedDetached"),
  uncommitted_changes: t("git.blockedChanges"),
  nothing_to_do: t("git.blockedNothing"),
  branch_checked_out: t("git.blockedElsewhere"),
  agent_worktree: t("git.blockedAgent"),
  turn_running: t("git.blockedTurn"),
};

/** 막는 이유를 한 문장으로 쓴다. 모르는 종류는 Gateway 의 글을 쓴다. */
export function blockerText(blocker: GitOperationBlocker, operation?: GitOperation["kind"]): string {
  if (operation === "stash_save" && blocker.code === "nothing_to_do") return t("git.nothingToStash");
  return BLOCKER_TEXT[blocker.code] ?? (blocker.message || blocker.code);
}

/** 일지의 기록을 한 줄로 쓴다. */
export function recordTitle(record: GitOperationRecord): string {
  const branch = record.operation.kind === "reset" ? record.after.branch : null;
  const title = operationTitle(record.operation, branch);
  return record.undoOf === null ? title : t("git.titleUndo", { title });
}

const STATUS_TEXT: Record<GitOperationStatus, string> = { started: t("git.endUnknown"), paused: t("common.paused"), aborted: t("git.aborted"), done: t("common.done"), failed: t("common.failed") };

export function recordStatus(record: GitOperationRecord): string {
  return record.undoneBy !== null ? t("git.undone") : STATUS_TEXT[record.status];
}

/** 실행이나 되돌리기 뒤에 보이는 한 줄이다. */
export interface OperationNotice {
  text: string;
  failed: boolean;
  /** 방금 끝난 작업이다. 되돌릴 수 있으면 알림에 되돌리기 단추가 있다. */
  record: GitOperationRecord | null;
}

/** 결과를 알림으로 쓴다. `undo` 는 되돌리기의 결과일 때이다. */
export function noticeFrom(outcome: GitOperationOutcome, undo: boolean): OperationNotice {
  switch (outcome.status) {
    case "done":
      if (outcome.record.status === "aborted") return { text: t("git.noticeAborted", { title: recordTitle(outcome.record) }), failed: false, record: null };
      return { text: t("git.noticeDone", { title: recordTitle(outcome.record) }), failed: false, record: outcome.record };
    case "paused": return { text: t("git.noticeStopped", { title: recordTitle(outcome.record), reason: outcome.record.error ?? t("git.fixConflicts") }), failed: false, record: outcome.record };
    case "failed":
      // git 이 파일을 쓰다가 멈췄을 수 있다 (다른 프로그램이 파일을 잡고 있었다). 작업 트리를 보게 한다.
      return { text: t("git.noticeFailed", { title: recordTitle(outcome.record), reason: outcome.record.error ?? "" }).replace(/\s+/g, " "), failed: true, record: null };
    case "stale": {
      const reason = outcome.plan.blockers.map((blocker) => blockerText(blocker, outcome.plan.operation.kind)).join(" ") || t("git.planDiffers");
      return { text: undo ? t("git.notUndone", { reason }) : t("git.notRun", { reason }), failed: true, record: null };
    }
    case "refused":
      return { text: undo ? t("git.undoStale") : t("git.notRun", { reason: outcome.message }), failed: true, record: null };
  }
}
