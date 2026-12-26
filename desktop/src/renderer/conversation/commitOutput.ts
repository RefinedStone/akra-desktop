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

/** 턴의 명령이 만든 커밋이다. 파일 변경 아이템은 `apply_patch` 로 고친 것만 있어서, 명령으로 고친 파일은 커밋에만 보인다. */
export function turnCommits(items: readonly ThreadItem[]): TurnCommit[] {
  const commits: TurnCommit[] = [];
  for (const item of items) {
    if (item.type !== "commandExecution" || item.status === "inProgress") continue;
    const made = commitsOf(item);
    // 고쳐 쓴 커밋은 앞의 커밋을 대신한다.
    if (made.length > 0 && /\scommit\b[^\n;|]*\s--amend\b/.test(item.command) && commits.at(-1)?.branch === made[0]!.branch) commits.pop();
    commits.push(...made);
  }
  return commits;
}
