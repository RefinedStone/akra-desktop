import { Fragment, useState, type FormEvent } from "react";
import { t } from "../../shared/i18n";
import type { GitRef } from "./gitGraph";
import { AgentArmedMark } from "../agentUi/AgentArmedMark";
import { AgentFillMark } from "../agentUi/AgentFillMark";
import { useArmedAction } from "../agentUi/invoke";

import { ALL_HISTORY, branchName, type GraphFilter } from "./graphView";
export function GraphFilters({ cwd, refs, applied, apply }: { cwd: string; refs: readonly GitRef[]; applied: GraphFilter; apply(value: GraphFilter): void }) {
  const [value, set] = useState(applied);
  const applyArmed = useArmedAction("git-graph/apply");
  const resetArmed = useArmedAction("git-graph/reset");
  const scope = value.branch.kind === "branch" ? value.branch.name : value.branch.kind;
  const submit = (event: FormEvent) => { event.preventDefault();
    // Gateway 는 `/` 로 나눈 저장소 상대 경로만 받는다. Windows 의 `src\a` 와 `./src` 도 쓸 수 있게 한다.
    const next = { ...value, path: value.path.trim().replaceAll("\\", "/").replace(/^\.?\/+/, "") };
    set(next); apply(next);
  };
  // 칸은 이 폼의 상태만 바꾼다. 그래프를 다시 읽는 것은 "필터 적용"과 "초기화"뿐이라 둘은 commit 이다 (plan 36 §5.3).
  const branches = refs.filter(r => r.kind === "local_branch" || r.kind === "remote_branch").map(r => (r.kind === "local_branch" ? "refs/heads/" : "refs/remotes/") + r.name);
  return <details className="work-section git-graph-filters" data-agent-surface="git-graph" data-agent-target={cwd}><summary data-agent-action="filters" data-agent-class="local">{t("git.graphFilter")}</summary><form onSubmit={submit}>
    <select aria-label={t("git.branchFilter")} value={scope} data-agent-field="branch" onChange={(event) => { const name = event.target.value; set({...value, branch: name === "all" || name === "local" || name === "thread" ? {kind:name} : {kind:"branch",name}}); }}>
      <option value="all">{t("git.all")}</option><option value="local">{t("git.myBranchesLocal")}</option><option value="thread">{t("git.threadBranch")}</option>
      {/* 걸어 둔 브랜치가 지워졌어도 고른 값을 그대로 보인다. */}
      {[...new Set([...branches, ...(value.branch.kind === "branch" ? [value.branch.name] : [])])].map(name => <option key={name} value={name}>{branchName(name)}</option>)}
    </select>
    <AgentFillMark name="git-graph/branch" />
    {([["path", t("git.repositoryPath")],["author",t("git.author")],["message",t("git.message")]] as const).map(([key,label]) => <Fragment key={key}><input aria-label={label} placeholder={label} value={value[key]} maxLength={1024} data-agent-field={key} onChange={e => set({...value,[key]:e.target.value})} /><AgentFillMark name={`git-graph/${key}`} /></Fragment>)}
    <label><input type="checkbox" checked={value.hide} data-agent-field="hide" onChange={e=>set({...value,hide:e.target.checked})} />{t("git.hideOthers")}</label>
    <AgentFillMark name="git-graph/hide" />
    <button type="submit" className={applyArmed ? "agent-armed" : undefined} data-agent-action="apply" data-agent-class="commit">{t("git.applyFilter")}</button><AgentArmedMark name="git-graph/apply" />
    <button type="button" className={resetArmed ? "agent-armed" : undefined} data-agent-action="reset" data-agent-class="commit" onClick={()=>{set(ALL_HISTORY);apply(ALL_HISTORY);}}>{t("git.reset")}</button><AgentArmedMark name="git-graph/reset" />
  </form></details>;
}
