import type { ThreadItem } from "../../shared/protocol/generated/v2/ThreadItem";

export interface TurnCommit { sha: string; branch: string; subject: string; added: number; removed: number }

// `git commit` 이 쓰는 글이다: `[branch 1234567] 제목`, 있으면 날짜 줄, ` 3 files changed, 10 insertions(+), 2 deletions(-)`.
const COMMIT = /^\[([^\]\n]+?) (?:\([^)\n]*\) )?([0-9a-f]{7,40})\] (.+)\n(?: (?!\d+ files? changed).*\n){0,4} \d+ files? changed(?:, (\d+) insertions?\(\+\))?(?:, (\d+) deletions?\(-\))?/gm;

/** 아이템은 바뀔 때 새 객체가 된다. 글이 올 때마다 모든 출력을 다시 읽지 않는다. */
const read = new WeakMap<ThreadItem, TurnCommit[]>();

function commitsOf(item: Extract<ThreadItem, { type: "commandExecution" }>): TurnCommit[] {
  const known = read.get(item);
  if (known) return known;
  const commits = [...(item.aggregatedOutput ?? "").replaceAll("\r\n", "\n").matchAll(COMMIT)]
    .map(([, branch = "", sha = "", subject = "", added = "0", removed = "0"]) => ({ sha, branch, subject: subject.trim(), added: Number(added), removed: Number(removed) }));
  read.set(item, commits);
  return commits;
}

/**
 * 턴의 명령이 만든 커밋이다. 파일 변경 아이템은 `apply_patch` 로 고친 것만 있어서, 명령으로 고친 파일은 커밋에만 보인다.
 * 지난 출력을 읽은 명령은 커밋을 만들지 않았다. 그래서 `git … commit` 을 실행한 명령만 읽는다.
 * shortcut: `--amend` 의 앞뒤 커밋이 모두 남는다. 출력만으로는 어느 저장소의 커밋을 고쳤는지 알 수 없다.
 */
export function turnCommits(items: readonly ThreadItem[]): TurnCommit[] {
  const commits = new Map<string, TurnCommit>();
  for (const item of items) {
    if (item.type !== "commandExecution" || item.status === "inProgress" || !/\bgit\b[\s\S]*\bcommit\b/.test(item.command)) continue;
    for (const commit of commitsOf(item)) commits.set(commit.sha.slice(0, 7), commit);
  }
  return [...commits.values()];
}
