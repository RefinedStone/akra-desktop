// plan 62 의 값 층이다 (plan 44 §5.2). `recording.json` 은 예제 저장소 하나를 실제 Gateway 로 읽은 답이다 (`akra/git/graph`,
// `akra/git/commit`). 레인, ref, 백업 ref 의 이름이 모두 Gateway 의 것이다. 계획은 Gateway 가 준 모양대로
// 여기서 계산한다. 이 파일은 화면 코드(`*.tsx`)를 읽지 않는다: node 의 시험도 이 파일을 읽는다.
import type { GatewayAnswer } from "../../src/renderer/scenario/scenarioBridge";
import type { GitGraphRow, GitRef, GitWorktree } from "../../src/renderer/git/gitGraph";
import type { GitOperation, GitOperationRecord } from "../../src/renderer/git/gitOperations";
import type { GraphFilter } from "../../src/renderer/git/graphView";
import type { GitBranchSummary } from "../../src/shared/bridge";
import type { Thread } from "../../src/shared/protocol/generated/v2/Thread";
import type { Turn } from "../../src/shared/protocol/generated/v2/Turn";
import recording from "./recording.json";

export const WORKSPACE = "/work/shop-api";
const PAGE_WORKSPACE = "/work/shop-api-page";
export const REPLY = "재고 확인과 차감을 한 트랜잭션으로 묶었습니다.";
const T0 = Math.floor(Date.now() / 1000);

const thread = (id: string, name: string, cwd: string, minutes: number): Thread => ({
  id, sessionId: `ses_${id}`, forkedFromId: null, parentThreadId: null, preview: name, ephemeral: false, section: null, sectionEnteredAt: null,
  projectId: null, historyMode: "paginated", modelProvider: "openai", model: "gpt-6-luna", reasoningEffort: null, createdAt: T0 - 90_000,
  updatedAt: T0 - minutes * 60, recencyAt: null, status: { type: "idle" }, path: null, cwd,
  cliVersion: "0.0.0", originator: null, source: "appServer", threadSource: null, agentNickname: null, agentRole: null, gitInfo: null, name, turns: [],
});
const THREADS = [thread("thr_stock", "재고가 음수가 되는 주문", WORKSPACE, 2), thread("thr_page", "주문 목록의 두 번째 쪽", PAGE_WORKSPACE, 40)];
const TURN: Turn = {
  id: "turn_1", rootTurnId: null, itemsView: "full", status: "completed", error: null, startedAt: T0 - 300, completedAt: T0 - 240, durationMs: 60_000,
  items: [
    { type: "userMessage", id: "item_u", clientId: null, content: [{ type: "text", text: "재고가 음수가 되지 않게 고쳐 줘.", text_elements: [] }] },
    { type: "agentMessage", id: "item_a", text: REPLY, phase: null, moderation: null, memoryCitation: null, delivery: null, questions: null },
  ],
};

// 녹화한 시각을 지금으로 옮긴다. 가장 새 커밋이 한 시간 전이다.
const shift = T0 - 3_600 - recording.at;
// 녹화한 Gateway 는 stash 의 안쪽 커밋도 주었다. 지금 Gateway 는 그 줄과 그리로 가는 선을 뺀다.
const [STASH, INNER] = recording.rows;
const ROWS: GitGraphRow[] = [{ ...STASH!, lanesOut: STASH!.lanesOut.slice(0, 1) }, ...recording.rows.slice(2)].map((row) => ({ backupOnly: false, ...row, lanesIn: row.parents[0] && row.id === INNER!.parents[0] ? [0] : row.lanesIn, authorTime: row.authorTime + shift }) as GitGraphRow);
const WORKTREES: GitWorktree[] = recording.worktrees;
const COMMITS = recording.commits as Record<string, { diff: string; message: string; authorTime: number; committerTime: number }>;
const PARENTS = new Map(ROWS.map((row) => [row.id, row.parents]));

/** 화면의 단추로 바뀌는 저장소이다. */
let head = { commit: recording.head, branch: "fix/stock-lock" as string | null };
let refs = recording.refs as GitRef[];
let version = 1;
const journal: GitOperationRecord[] = [];

function reach(from: readonly string[]): Set<string> {
  const seen = new Set<string>();
  const queue = [...from];
  for (let id = queue.pop(); id !== undefined; id = queue.pop()) {
    if (seen.has(id)) continue;
    seen.add(id);
    queue.push(...(PARENTS.get(id) ?? []));
  }
  return seen;
}

function plan(operation: GitOperation) {
  const moved = operation.kind === "move_branch" ? operation.branch : null;
  const place = moved === null ? head : { commit: refs.find((ref) => ref.kind === "local_branch" && ref.name === moved)!.target, branch: moved };
  const checkout = operation.kind === "checkout_branch" || operation.kind === "checkout_commit";
  const base = { operation, branch: checkout ? null : place.branch, before: place, expectation: { head, branchCommit: null }, blockers: [] as { code: string; message: string }[], impact: null as unknown };
  if (operation.kind === "checkout_branch") return { ...base, after: { commit: refs.find((ref) => ref.kind === "local_branch" && ref.name === operation.branch)!.target, branch: operation.branch } };
  if (operation.kind === "checkout_commit") return { ...base, after: { commit: operation.target, branch: null } };
  if (operation.kind === "stash_save") return { ...base, after: head, blockers: [{ code: "nothing_to_do", message: "there are no tracked changes to stash" }] };
  if (operation.kind === "stash_apply") return { ...base, after: head };
  if (operation.kind === "merge") {
    const merged = reach([head.commit]).has(operation.source);
    return { ...base, after: null, picks: [{ commit: operation.source, prediction: { status: merged ? "already_applied" : "clean" } }], blockers: merged ? [{ code: "nothing_to_do", message: "the branch already includes this commit" }] : [] };
  }
  if (operation.kind === "cherry_pick" || operation.kind === "rebase") return { ...base, after: null, picks: operation.commits.map((commit) => ({ commit, prediction: { status: "clean" } })) };
  const target = operation.kind === "realign" ? operation.base : operation.target;
  const from = reach([place.commit]), to = reach([target]);
  const others = reach([target, ...refs.filter((ref) => (ref.kind === "local_branch" || ref.kind === "remote_branch" || ref.kind === "tag") && ref.name !== place.branch).map((ref) => ref.target)]);
  const dropped = [...from].filter((id) => !to.has(id));
  const impact = { dropped: dropped.length, unreachable: dropped.filter((id) => !others.has(id)).length, gained: [...to].filter((id) => !from.has(id)).length };
  // 녹화한 예측이다: 갈라진 뒤의 내 커밋을 모두 올리면 충돌이 없다. 앞의 커밋을 빼면 첫 커밋이 충돌한다.
  const whole = operation.kind === "realign" && dropped.every((id) => operation.commits.includes(id));
  const picks = operation.kind === "realign" ? { picks: operation.commits.map((commit, index) => ({ commit, prediction: whole ? { status: "clean" } : index === 0 ? { status: "conflict", paths: ["src/stock/reserve.ts"] } : { status: "after_conflict" } })) } : {};
  return { ...base, after: { commit: target, branch: place.branch }, impact, ...picks };
}

// "conflict" 단계이다: Akra 로 feat/order-page 를 합치다가 충돌한 채 남은 작업이다.
const PAUSED: GitOperationRecord = { opId: "20261228T000203Z-0000001f", operation: { kind: "merge", source: refs.find((ref) => ref.name === "feat/order-page")!.target }, worktree: WORKSPACE, before: head, after: head, backupRef: null, status: "paused", startedAt: T0 - 600, error: null, undoOf: null, undoneBy: null };
let aborted = false;

function moveTo(operation: GitOperation, to: { commit: string; branch: string | null }) {
  const branch = operation.kind === "move_branch" ? operation.branch : operation.kind === "reset" ? head.branch : null;
  if (operation.kind !== "move_branch") head = to;
  refs = refs.map((ref) => ref.kind !== "local_branch" ? ref : { ...ref, target: ref.name === branch ? to.commit : ref.target, head: ref.name === head.branch });
  version += 1;
}

const MOVES: readonly GitOperation["kind"][] = ["reset", "move_branch", "checkout_branch", "checkout_commit"];
function execute(operation: GitOperation, undoOf: string | null = null) {
  if (!MOVES.includes(operation.kind)) return { status: "refused", message: "시나리오는 새 커밋을 만드는 작업을 실행하지 않습니다." };
  const { before, after } = plan(operation);
  const record: GitOperationRecord = { opId: `20261228T0${version}0203Z-0000002b`, operation, worktree: WORKSPACE, before, after: after!, backupRef: null, status: "done", startedAt: T0, error: null, undoOf, undoneBy: null };
  moveTo(operation, after!);
  journal.unshift(record);
  return { status: "done", record };
}

function undo(opId: string) {
  const record = journal.find((each) => each.opId === opId)!;
  moveTo(record.operation, record.before);
  const undone = { ...record, opId: `${opId}-undo`, before: record.after, after: record.before, undoOf: opId };
  journal.splice(journal.indexOf(record), 1, { ...record, undoneBy: undone.opId });
  journal.unshift(undone);
  return { status: "done", record: undone };
}

const tipOf = (name: string) => refs.find((ref) => ref.name === name && (ref.kind === "local_branch" || ref.kind === "remote_branch"))?.target ?? null;
const BASE = "origin/main";
const minus = (from: string, to: string | null) => {
  const without = to === null ? new Set<string>() : reach([to]);
  const has = reach([from]);
  return ROWS.filter((row) => has.has(row.id) && !without.has(row.id));
};

/** 지금 브랜치와 기준 브랜치의 차이이다. */
export function branchSummary(): GitBranchSummary {
  const remote = head.branch && tipOf(`origin/${head.branch}`), ahead = minus(head.commit, tipOf(BASE)), behind = minus(tipOf(BASE)!, head.commit);
  const unpushed = remote && new Set(minus(head.commit, remote).map((row) => row.id));
  return {
    ok: true, branch: head.branch, remoteBranch: remote ? `origin/${head.branch}` : null, headOid: head.commit, repository: "example/shop-api", base: BASE,
    distance: { ahead: ahead.length, behind: behind.length, unpushed: unpushed ? unpushed.size : ahead.length }, hasUnpushedCommits: unpushed ? unpushed.size > 0 : ahead.length > 0,
    commits: ahead.map((row) => ({ sha: row.id, shortSha: row.id.slice(0, 7), committedAt: row.authorTime, author: row.authorName, subject: row.subject, pushed: unpushed ? !unpushed.has(row.id) : false })),
    truncated: false, pullRequest: null, pullRequestError: null,
  };
}

function graph(filter?: GraphFilter) {
  const scopes = { all: null, local: "local_branch", thread: "thread" } as const;
  let rows = ROWS;
  if (filter) {
    const kind = filter.branch.kind;
    const name = filter.branch.kind === "branch" ? filter.branch.name.replace(/^refs\/(heads|remotes)\//, "") : null;
    const tips = name !== null ? refs.filter((ref) => ref.name === name) : kind === "thread" ? [{ target: head.commit }] : kind === "local" ? refs.filter((ref) => ref.kind === scopes.local) : null;
    const inScope = tips && reach(tips.map((ref) => ref.target));
    const matches = (row: GitGraphRow) => (!inScope || inScope.has(row.id)) && row.authorName.includes(filter.author)
      && COMMITS[row.id]!.message.includes(filter.message) && (filter.path === "" || COMMITS[row.id]!.diff.includes(` b/${filter.path}`));
    rows = filter.hide ? ROWS.filter(matches) : ROWS.map((row) => matches(row) ? row : { ...row, outsideFilter: true });
  }
  return { repository: true, stale: false, head: head.commit, refsDigest: `v${version}`, refs, worktrees: WORKTREES.map((tree) => tree.path === WORKSPACE ? { ...tree, head: head.commit, branch: head.branch } : tree), rows, next: null };
}

export function answer(method: string, params: unknown, stage: string): GatewayAnswer | undefined {
  if (method === "thread/list") return { result: { data: THREADS, nextCursor: null, backwardsCursor: null } };
  if (method === "thread/resume" || method === "thread/read") {
    const found = THREADS.find(({ id }) => id === (params as { threadId: string }).threadId) ?? THREADS[0]!;
    return { result: { thread: found, model: found.model, modelProvider: "openai", serviceTier: null, cwd: found.cwd } };
  }
  if (method === "thread/turns/list") return { result: { data: [TURN], nextCursor: null, backwardsCursor: null } };
  const failed = stage === "failed";
  // 실제로 본 오류이다: 저장소의 파일을 잠깐 열지 못하면 git 이 이 글로 실패한다.
  if (method === "akra/git/graph") return failed ? { error: { code: -32000, message: "git for-each-ref failed: fatal: missing object f2b23e47 for refs/heads/main" } } : { result: graph((params as { filter?: GraphFilter }).filter) };
  if (method === "akra/git/refs") return failed ? { error: { code: -32000, message: "git for-each-ref failed" } }
    : { result: { repository: true, refsDigest: `v${version}`, operationInProgress: stage === "conflict" && !aborted ? "merge" : null, conflictedFiles: stage === "conflict" && !aborted ? 2 : 0 } };
  if (method === "akra/git/commit") {
    const found = COMMITS[(params as { commit: string }).commit];
    return { result: { commit: found ? { ...found, authorTime: found.authorTime + shift, committerTime: found.committerTime + shift } : null } };
  }
  if (method === "akra/git/resolvePick") {
    const { action } = params as { action: string };
    if (action === "continue") return { error: { code: -32000, message: "충돌한 파일이 남아 있습니다." } };
    aborted = true;
    return { result: { status: "done", record: { ...PAUSED, status: "aborted" } } };
  }
  const { operation, opId } = (params ?? {}) as { operation: GitOperation; opId: string };
  if (method === "akra/git/plan") {
    const planned = plan(operation);
    return { result: stage === "conflict" ? { ...planned, blockers: aborted ? planned.blockers : [{ code: "operation_in_progress", message: "another git operation is in progress" }] } : planned };
  }
  if (method === "akra/git/execute") return { result: execute(operation) };
  if (method === "akra/git/undo") return { result: undo(opId) };
  if (method === "akra/git/operations") return { result: { operations: stage === "conflict" ? [{ ...PAUSED, status: aborted ? "aborted" : "paused" }] : [...journal] } };
  return undefined;
}
