import { t } from "../../shared/i18n";
import { DRAG_BRANCH } from "./GroupPlanControls";
import { memo } from "react";
import { Icon } from "../design/icons";
import { type GitGraphRow, type GitRefLabel, type GitThreadBadge, relativeTime, shortSha } from "./gitGraph";
import { laneColorIndex, laneX, NODE_RADIUS, ROW_HEIGHT, rowPaths } from "./graphGeometry";

const REF_KIND_TITLE: Partial<Record<GitRefLabel["kind"], string>> = { backup: t("git.backup"), tag: t("git.tag"), stash: t("git.stashed") };
/** 지금 브랜치의 이름은 위의 카드에 있다. 백업과 stash 의 이름은 사람에게 뜻이 없다. 전체 이름은 title 에 있다. */
const labelText = (label: GitRefLabel) => label.kind === "backup" || label.kind === "stash" ? REF_KIND_TITLE[label.kind] : label.head && label.kind === "local_branch" ? t("git.now") : label.name;
/** git 이 지은 stash 의 제목("WIP on main: 1a2b3c4 ...")은 치워 둔 브랜치만 쓴다. */
const rowSubject = (row: GitGraphRow, labels: readonly GitRefLabel[] | undefined) =>
  labels?.some((label) => label.kind === "stash") ? row.subject.replace(/^WIP on ([^:]+): .*$/, (_, branch: string) => t("git.stashedOn", { branch })) : row.subject;

function RefChip({ label }: { label: GitRefLabel }) {
  const kind = REF_KIND_TITLE[label.kind];
  const title = label.syncedRemotes.length > 0 ? t("git.sameCommit", { name: label.name, remotes: label.syncedRemotes.join(", ") }) : kind ? `${kind} ${label.name}` : label.name;
  return (
    <span draggable={label.head && label.kind === "local_branch"} onDragStart={e=>{if(label.head && label.kind==="local_branch"){e.dataTransfer.setData(DRAG_BRANCH,label.name);e.dataTransfer.effectAllowed="move";}}} className={`git-ref git-ref-${label.kind}${label.head ? " git-ref-current" : ""}`} title={title} data-testid="git-graph-ref">
      {labelText(label)}
    </span>
  );
}

function ThreadBadge({ badge, onOpenThread }: { badge: GitThreadBadge; onOpenThread(threadId: string): void }) {
  const title = badge.threadCount > 1 ? t("git.threadAndMore", { title: badge.title, count: badge.threadCount - 1 }) : badge.title;
  return (
    <button
      type="button"
      className="icon-button git-thread-badge"
      aria-label={t("git.openThreadNamed", { title: badge.title })}
      title={t("git.openThread", { title, path: badge.worktreePath })}
      data-testid="git-graph-thread"
      onClick={(event) => {
        // 줄을 고르지 않는다. 배지는 스레드로 간다.
        event.stopPropagation();
        onOpenThread(badge.threadId);
      }}
    >
      <Icon name="message" size={13} />
    </button>
  );
}

const GraphCell = memo(function GraphCell({ row, width, head, planned }: { row: GitGraphRow; width: number; head: boolean; planned: boolean }) {
  return (
    <svg className="git-graph-cell" width={width} height={ROW_HEIGHT} aria-hidden="true">
      {rowPaths(row).map((path, index) => (
        <path key={index} d={path.d} className={`git-lane-${laneColorIndex(path.colorLane)}`} />
      ))}
      <circle cx={laneX(row.lane)} cy={ROW_HEIGHT / 2} r={NODE_RADIUS} className={`git-node git-lane-${laneColorIndex(row.lane)}${head ? " git-node-head" : ""}`} />
      {planned && <circle cx={laneX(row.lane)} cy={ROW_HEIGHT / 2} r={NODE_RADIUS + 3} className="git-node-planned" />}
    </svg>
  );
});

interface GraphRowProps {
  row: GitGraphRow;
  width: number;
  labels: GitRefLabel[] | undefined;
  badges: GitThreadBadge[] | undefined;
  head: boolean;
  /** 열린 계획이 이 커밋으로 옮기는 브랜치(또는 HEAD)이다. 점선으로 그린다. */
  planned: { name: string; title: string } | undefined;
  now: number;
  openThreadId: string | null;
  onOpenThread(threadId: string): void;
}

export const GraphRow = memo(function GraphRow({ row, width, labels, badges, head, planned, now, openThreadId, onOpenThread }: GraphRowProps) {
  return (
    <>
      <GraphCell row={row} width={width} head={head} planned={planned !== undefined} />
      <span className="git-row-main">
        {planned && (
          <span className="git-ref git-ref-planned" title={t("git.planIs", { plan: planned.title })} data-testid="git-graph-planned">
            {planned.name}
          </span>
        )}
        {labels?.map((label) => <RefChip key={`${label.kind}:${label.name}`} label={label} />)}
        <span className="git-row-subject" title={row.subject}>
          {rowSubject(row, labels)}
        </span>
      </span>
      {/* 열려 있는 스레드의 단추는 할 일이 없으므로 뺀다. */}
      {badges?.filter((badge) => badge.threadId !== openThreadId).map((badge) => <ThreadBadge key={badge.worktreePath} badge={badge} onOpenThread={onOpenThread} />)}
      <span className="git-row-author muted" title={row.authorName}>
        {row.authorName}
      </span>
      <span className="git-row-time muted">{relativeTime(row.authorTime, now)}</span>
      <code className="git-row-sha muted" title={row.id}>
        {shortSha(row.id)}
      </code>
    </>
  );
});
