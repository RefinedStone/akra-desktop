import type { AkraBridge, GitBranchSummary, ReturnToBaseResult } from "../../shared/bridge";
import { t } from "../../shared/i18n";
import { turnInWorktree, useTurnInWorktree } from "../session/turnInWorktree";
import type { WorkingTree } from "./WorkingTreePanel";

type Base = NonNullable<Extract<GitBranchSummary, { ok: true }>["returnTo"]>;

/** 병합된 브랜치를 떠나 갈 브랜치이다. 커밋하지 않은 변경이 있거나 저장소에서 턴이 돌면 없다. 새 파일은 그대로 남으므로 막지 않는다. */
export function useReturnBase(tree: WorkingTree): Base | undefined {
  const status = tree.panel.phase === "loaded" ? tree.panel.result : null;
  const summary = tree.branch.phase === "loaded" ? tree.branch.summary : null;
  const base = status?.ok && summary?.ok && status.branch === summary.branch && !status.truncated && status.files.every((file) => file.untracked) ? summary.returnTo : undefined;
  return useTurnInWorktree(tree.cwd, base ? [{ path: base.root }] : null) ? undefined : base;
}

/** `origin` 을 가져온 뒤에 `base` 로 간다. 한 일을 말하는 글을 준다. 가지 않았으면 그 까닭으로 실패한다. */
export async function returnToBase(git: Pick<AkraBridge, "gitFetch" | "gitReturnToBase">, cwd: string, from: string, headOid: string, base: Base): Promise<string> {
  const fetched = await git.gitFetch(cwd);
  if (!fetched.ok) throw new Error(fetched.message);
  // 가져오는 데 몇 분이 걸릴 수 있다. 그동안 새 턴을 시작했으면 에이전트 아래에서 파일을 바꾸지 않는다.
  if (await turnInWorktree(cwd, [{ path: base.root }])) throw new Error(t("conversation.returnTurnStarted"));
  const result = await git.gitReturnToBase(cwd, { from, headOid, base: base.name });
  if (!result.ok) throw new Error(result.message);
  return returnedMessage(from, base.name, result);
}

function returnedMessage(from: string, base: string, { updated, warning }: Extract<ReturnToBaseResult, { ok: true }>): string {
  const done = updated ? t("conversation.returned", { base })
    : t("conversation.returnedNoPull", { base });
  return [done, t("conversation.branchLeft", { branch: from }), warning && t("conversation.gitWarning", { warning })].filter(Boolean).join(" ");
}
