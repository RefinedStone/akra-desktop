// 지금 브랜치와 기준 브랜치의 차이이다. 기준은 변경 패널과 같이 `gitBranchSummary` 가 정한다 (plan 62 Q-62-2).
import { useEffect, useMemo, useState } from "react";

import type { GitBranchSummary } from "../../shared/bridge";
import { commitsSince } from "./branchDistance";
import type { GitGraphRow, LoadedGitGraph } from "./gitGraph";

export type BranchDistance =
  | { phase: "reading" }
  | { phase: "failed"; message: string }
  | {
      phase: "known";
      /** 비교한 기준 브랜치이다 (`origin/main`). 찾지 못했으면 `null` 이다. */
      base: { ref: string; name: string; tip: string } | null;
      ahead: number;
      behind: number;
      /** 이 브랜치에만 있는 줄과 기준에만 있는 줄이다. 읽은 줄로 다 알 수 없으면 `null` 이다. */
      own: readonly GitGraphRow[] | null;
      incoming: readonly GitGraphRow[] | null;
      /** 이 브랜치를 push 한 적이 있다. */
      published: boolean;
      /** 이 브랜치의 커밋 가운데 push 하지 않은 수이다. 모르면 `null` 이다. */
      unpushedCount: number | null;
      /** 목록에서 push 전인 커밋이다. 목록은 가장 새 커밋 100개까지이다. */
      unpushed: ReadonlySet<string>;
      /** 이 브랜치에서 이미 push 한 커밋이다. 목록이 잘려서 모르면 `null` 이다. */
      isPushed(commit: string): boolean | null;
      /** 기준의 새 커밋을 이 브랜치에 받을 때이다. PR 이 병합된 브랜치와 기준으로 PR 을 보내는 브랜치는 받지 않는다. */
      receives: boolean;
    };

/** `history` 는 거리를 셀 줄이다. 숨긴 줄이 있으면 비어 있다. */
export function useBranchDistance(cwd: string | null, graph: LoadedGitGraph | null, history: readonly GitGraphRow[]): BranchDistance {
  const [summary, setSummary] = useState<GitBranchSummary | null>(null);
  const digest = graph?.repository && graph.head ? graph.refsDigest : null;
  useEffect(() => {
    if (!cwd || digest === null) return undefined;
    let current = true;
    window.akra.gitBranchSummary(cwd, false).then(
      (read) => current && setSummary(read),
      (error: unknown) => current && setSummary({ ok: false, message: error instanceof Error ? error.message : String(error) }),
    );
    return () => { current = false; };
  }, [cwd, digest]);

  return useMemo((): BranchDistance => {
    if (!summary || !graph) return { phase: "reading" };
    if (!summary.ok) return { phase: "failed", message: summary.message };
    // 저장소가 바뀐 뒤에 아직 다시 읽지 않은 값이다.
    if (summary.headOid !== graph.head) return { phase: "reading" };
    const { base: ref, distance, commits, branch, pullRequest } = summary;
    const tip = graph.refs.find((each) => each.kind === "remote_branch" && each.name === ref)?.target;
    const base = ref && tip && distance ? { ref, name: ref.replace(/^origin\//, ""), tip } : null;
    const merged = pullRequest?.state === "MERGED" && (!pullRequest.headOid || pullRequest.headOid === summary.headOid);
    const listed = new Map(commits.map((commit) => [commit.sha, commit.pushed]));
    return {
      phase: "known", base, ahead: distance?.ahead ?? 0, behind: distance?.behind ?? 0,
      own: base && commitsSince(history, graph.head!, base.tip), incoming: base && commitsSince(history, base.tip, graph.head!),
      published: summary.remoteBranch !== null, unpushedCount: distance?.unpushed ?? null,
      unpushed: new Set(commits.filter((commit) => commit.pushed === false).map((commit) => commit.sha)),
      isPushed: (commit) => listed.has(commit) ? listed.get(commit)! : summary.truncated ? null : false,
      receives: base !== null && branch !== null && branch !== base.name && !merged && !summary.landing,
    };
  }, [summary, graph, history]);
}
