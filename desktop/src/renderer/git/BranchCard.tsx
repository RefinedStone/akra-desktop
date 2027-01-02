// 지금 브랜치의 자리이다 (plan 62 시안 A): 기준 브랜치와의 차이, 그 새 커밋을 받는 단추, 저장소 전체의 작업.
import { type ReactNode, useState } from "react";

import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { MenuItem, PopMenu } from "../design/PopMenu";
import { BranchCleanup } from "./BranchCleanup";
import { commitsToMove } from "./branchDistance";
import type { GitGraphRow, LoadedGitGraph } from "./gitGraph";
import { RemoteFetch } from "./RemoteFetch";
import type { BranchDistance } from "./useBranchDistance";
import type { GitPlan } from "./useGitPlan";

type Known = Extract<BranchDistance, { phase: "known" }>;

/** 차이를 한 문장으로 쓴다. 모르는 것은 모른다고 한다. */
function distanceText(distance: BranchDistance): string {
  if (distance.phase === "reading") return t("git.distanceReading");
  if (distance.phase === "failed") return t("git.distanceFailed", { reason: distance.message });
  const { base, ahead, behind, published, unpushedCount } = distance;
  if (!base) return t("git.baseUnknown");
  const push = unpushedCount === null ? t("git.pushUnknown") : !published ? t("git.neverPushed") : unpushedCount > 0 ? t("git.unpushedCount", { count: unpushedCount }) : null;
  const own = ahead === 0 ? t("git.ownNone") : `${t("git.ownCount", { count: ahead })}${push === null ? "" : ` (${push})`}`;
  return `${own} · ${behind === 0 ? t("git.baseNone", { base: base.ref }) : t("git.baseCount", { base: base.ref, count: behind })}`;
}

/** 기준 브랜치의 새 커밋을 받는다. 합치기는 push 한 커밋의 sha 를 바꾸지 않으므로 먼저 둔다 (Q-62-3). */
function ReceiveButtons({ graph, history, distance, disabled, ask }: { graph: LoadedGitGraph; history: readonly GitGraphRow[]; distance: Known; disabled: boolean; ask: GitPlan["ask"] }) {
  const { base, ahead, behind } = distance;
  if (!base || !graph.head) return null;
  const move = commitsToMove(history, graph.head, base.tip, []);
  return <>
    <div className="git-buttons">
      <button type="button" className="primary" disabled={disabled} title={t("git.mergeBaseHint", { base: base.name })} data-testid="git-branch-merge"
        onClick={() => ask("branch", { kind: "merge", source: base.tip }, t("git.mergeBaseTitle", { base: base.name, count: behind }))}>{t("git.mergeBase", { base: base.name })}</button>
      {ahead > 0 && <button type="button" disabled={disabled || "reason" in move} title={t("git.moveOnBaseHint", { base: base.name })} data-testid="git-branch-move"
        onClick={() => "commits" in move && ask("branch", { kind: "realign", base: base.tip, commits: move.commits }, t("git.moveOnBaseTitle", { base: base.name, count: move.commits.length }))}>{t("git.moveOnBase", { base: base.name })}</button>}
    </div>
    {ahead > 0 && "reason" in move && <p className="muted" data-testid="git-branch-move-reason">{t("git.moveOnBase", { base: base.name })}: {move.reason}</p>}
  </>;
}

interface Props {
  cwd: string;
  graph: LoadedGitGraph;
  /** 거리를 셀 줄이다. 숨긴 줄이 있으면 비어 있다. */
  history: readonly GitGraphRow[];
  /** 지금 브랜치의 이름이거나 짧은 sha 이다. 커밋이 없으면 `null` 이다. */
  current: string | null;
  distance: BranchDistance;
  disabled: boolean;
  /** 끝나지 않은 작업이 있거나 계획이 열려 있으면 받는 단추를 숨긴다. */
  idle: boolean;
  /** 작업 기록의 수이다. */
  records: number;
  ask: GitPlan["ask"];
  onReload(): void;
  /** 저장소가 바뀌었을 수 있다. 보던 자리를 지키며 다시 읽는다. */
  onChanged(): void;
  onLog(): void;
  children: ReactNode;
}

export function BranchCard({ cwd, graph, history, current, distance, disabled, idle, records, ask, onReload, onChanged, onLog, children }: Props) {
  const [cleaning, setCleaning] = useState(false);
  const stash = graph.refs.find((ref) => ref.kind === "stash");
  const known = distance.phase === "known" ? distance : null;
  const item = (label: string, onClick: () => void, off = disabled) => (close: () => void) => <MenuItem key={label} disabled={off} onClick={() => { close(); onClick(); }}>{label}</MenuItem>;
  const items = [
    item(t("git.putAside"), () => ask("branch", { kind: "stash_save" }, t("git.putAside"))),
    ...(stash ? [item(t("git.bringBack"), () => ask("branch", { kind: "stash_apply", source: stash.target }, t("git.bringBackTitle")))] : []),
    item(t("git.history", { count: records }), onLog, records === 0),
    item(t("git.cleanup"), () => setCleaning(true), false),
  ];
  return (
    <section className="git-branch-card" aria-label={t("git.thisBranch")} data-testid="git-branch-card">
      <header>
        <Icon name="branch" size={14} /><strong data-testid="git-graph-head">{current ?? t("git.noCommit")}</strong>
        <button type="button" className="icon-button" title={t("common.refresh")} aria-label={t("common.refresh")} onClick={onReload} data-testid="git-graph-refresh"><Icon name="refresh" size={14} /></button>
        <PopMenu name={t("git.repositoryActions")} icon="more" testId="git-repository-menu">{(close) => items.map((render) => render(close))}</PopMenu>
      </header>
      {graph.head && <p className={distance.phase === "failed" ? "error" : undefined} data-testid="git-branch-distance">{distanceText(distance)}</p>}
      {children}
      {idle && known?.receives && known.behind > 0 && <ReceiveButtons graph={graph} history={history} distance={known} disabled={disabled} ask={ask} />}
      {/* 기준 브랜치에 있으면 가져온 커밋을 그 브랜치에 받기까지 한다. */}
      {known?.base && <RemoteFetch cwd={cwd} receive={current === known.base.name} onFetched={onChanged} />}
      {cleaning && <BranchCleanup cwd={cwd} close={() => setCleaning(false)} onDeleted={onChanged} />}
    </section>
  );
}
