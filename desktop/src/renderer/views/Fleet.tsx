// 현황판이다 (plan 53): 모든 저장소에서 내가 할 일을 급한 순서로 한 목록에 놓고, 그 자리에서 끝내거나 해당 화면을 연다.
import { useEffect, useMemo, useState, type ReactNode } from "react";

import { locale, t } from "../../shared/i18n";
import type { AttentionItem } from "../../shared/kernel-protocol/generated";
import { attentionFailureTurn } from "../conversation/attentionFailure";
import { APPROVAL_TITLE } from "../conversation/ApprovalPrompt";
import { Icon } from "../design/icons";
import { MenuItem, openOnRightClick, PopMenu } from "../design/PopMenu";
import { useSettledClicks } from "../design/useSettledClicks";
import { writeAttentionPreference } from "../kernel/attentionPreferences";
import { attentionCauseText } from "../kernel/attentionWords";
import { FLEET_GROUPS, fleetFollows, type FleetDemand } from "../kernel/fleetDemands";
import { preferencesChanged, refreshFleet, useFleetFeed, useFleetRows, type FleetRow } from "../kernel/fleetFeed";
import type { PrCreationOfferDecision, PrCreationOfferOutcome } from "../kernel/kernelConnection";
import { PrCreationOfferActions } from "../kernel/PrCreationOfferActions";
import { useDesktopStore } from "../session/desktopStore";
import { goalStatus, progress, type Goal } from "../session/goalControl";
import { useGoalFeed } from "../session/goalFeed";
import { openNewThread } from "../session/newThread";
import { toast } from "../session/uiStore";
import { StatusMark } from "../sidebar/Sidebar";
import { isClaudeThread, usePcThreads } from "../sidebar/pcThreads";
import { claudePlace, useFolderParents } from "../sidebar/resumeThreads";
import { folderName, inOrder, isJustNow, placeName, relativeAge, type ListedThread } from "../sidebar/threadStatus";
import { FleetApproval, FleetFailure, useFailureReader, type FleetApprovalDecision, type ReadAttentionFailure } from "./FleetAttentionActions";

/** shortcut: 작업 중과 읽을 것은 최근 30개까지만 그린다. 스레드가 수천 개일 때 화면이 느려지지 않게 한다. */
const FOLLOW_LIMIT = 30;
const SNOOZE_MS = 60 * 60 * 1000;

const OPEN: Record<AttentionItem["subject"]["kind"], string> = {
  thread: t("common.openConversation"), task: t("views.openTask"), pull_request: t("views.openPullRequest"), issue_decision: t("views.openIssue"), repository: t("views.openPlan"),
};

interface FleetProps {
  onOpenThread(threadId: string): void;
  onOpenItem(item: AttentionItem): void;
  onOpenGoal(goal: Goal): void;
  workspace: string | null;
  onWorkspace(path: string): void;
  onDecidePrCreationOffer(item: AttentionItem, decision: PrCreationOfferDecision): Promise<PrCreationOfferOutcome>;
  onAnswerApproval: FleetApprovalDecision;
  onReadFailure: ReadAttentionFailure;
  /** 연결된 저장소의 항목을 다시 읽는다. 다른 저장소는 현황판이 직접 읽는다. */
  onRefresh(): void;
}

type RowActions = Pick<FleetProps, "onOpenThread" | "onOpenGoal" | "onWorkspace" | "onDecidePrCreationOffer" | "onAnswerApproval" | "onReadFailure"> & {
  /** 다른 저장소의 항목이면 그 저장소에 연결한 뒤에 연다. */
  openItem(demand: Extract<FleetDemand, { kind: "item" }>): void;
};
type SavePreference = (demand: Extract<FleetDemand, { kind: "item" }>, field: "pinned" | "snoozedUntil", on: boolean) => void;

function words(demand: FleetDemand): { title: string; text: string } {
  switch (demand.kind) {
    case "item": return { title: demand.item.summary, text: attentionCauseText(demand.item.cause) };
    case "approval": return { title: demand.thread.title, text: APPROVAL_TITLE[demand.approval.kind] };
    case "question": return { title: demand.thread.title, text: demand.terminal ? (demand.terminal === "approval" ? t("sidebar.terminalApproval") : t("sidebar.terminalAnswer")) : t("views.waitsForAnswer") };
    case "failure": return { title: demand.thread.title, text: attentionCauseText("turn_failed") };
    case "goal": return { title: demand.goal.goal, text: `${goalStatus(demand.goal)} · ${progress(demand.goal).percent}%` };
  }
}

/** 같은 폴더에서 두 앱이 일할 수 있다. */
const place = (cwd: string, threadId: string | undefined, parents: ReadonlyMap<string, string>) => threadId && isClaudeThread(threadId) ? claudePlace(cwd, parents) : placeName(cwd, parents);

/** 저장소, 대화, 지난 시간이다. 커널이 시각을 주지 않은 것에는 적지 않는다. */
function where(demand: FleetDemand, title: string, parents: ReadonlyMap<string, string>): string[] {
  if (demand.kind === "goal") return [demand.goal.host];
  const at = demand.kind === "item" ? Date.parse(demand.item.updated_at ?? "") / 1000 : demand.thread.updatedAt;
  const now = Date.now(), age = relativeAge(at, now);
  return [place(demand.workspace, demand.thread?.id, parents), demand.thread && demand.thread.title !== title ? demand.thread.title : "", Number.isFinite(at) ? (isJustNow(at, now) ? age : t("common.ago", { age })) : ""].filter(Boolean);
}

function DemandRow({ row: { demand, pinned, snoozed }, attached, save, actions }: {
  row: FleetRow; attached: boolean; save: SavePreference; actions: RowActions;
}) {
  const failed = demand.kind === "item" && attached && attentionFailureTurn(demand.item) !== null ? demand.item : null;
  const reader = useFailureReader(failed, actions.onReadFailure);
  const { title, text } = words(demand);
  const parents = useFolderParents();
  const open = () => demand.kind === "item" ? actions.openItem(demand) : demand.kind === "goal" ? actions.onOpenGoal(demand.goal) : actions.onOpenThread(demand.thread.id);
  const button = (label: string, run: () => void) => <button type="button" className="button" onClick={run}>{label}</button>;
  let main: ReactNode;
  if (demand.kind === "approval") {
    main = <>
      <button type="button" className="button primary" onClick={() => actions.onAnswerApproval(demand.approval, "accept")}>{t("common.allow")}</button>
      {button(t("common.deny"), () => actions.onAnswerApproval(demand.approval, "decline"))}
    </>;
  } else if (demand.kind === "item" && demand.item.cause === "pr_creation_offered") {
    // 결정은 연결된 커널에만 보낸다. 다른 저장소의 제안은 그 저장소에 연결한 뒤에 정한다.
    main = attached ? <PrCreationOfferActions item={demand.item} onDecide={actions.onDecidePrCreationOffer} /> : button(t("views.connectRepository"), () => actions.onWorkspace(demand.workspace));
  } else main = button(demand.kind === "item" ? OPEN[demand.item.subject.kind] : demand.kind === "goal" ? t("views.openGoal") : t("common.openConversation"), open);
  return (
    <li className="fleet-row" data-testid={demand.kind === "goal" ? "fleet-goal" : "fleet-row"} data-group={demand.group} data-workspace={demand.workspace ?? undefined}
      onContextMenu={(event) => {
        const menu = event.currentTarget.querySelector<HTMLButtonElement>("[data-testid=fleet-menu]"), selected = window.getSelection();
        // 이 줄에 고른 글이 있으면 그 글을 복사하는 메뉴가 먼저이다.
        if (menu && !(selected?.isCollapsed === false && selected.containsNode(event.currentTarget, true))) openOnRightClick(event, () => menu.click());
      }}>
      <span className="fleet-dot" aria-hidden />
      <div className="fleet-text">
        <button type="button" className="fleet-title" onClick={open}>{title}</button>
        <p title={demand.workspace ?? undefined}>{[pinned && t("common.pinned"), text.replace(/\.$/, ""), ...where(demand, title, parents)].filter(Boolean).join(" · ")}</p>
        {demand.kind === "approval" && <FleetApproval approval={demand.approval} cwd={demand.thread.cwd} />}
        {failed && <FleetFailure reader={reader} />}
      </div>
      <div className="fleet-actions">
        {main}
        {demand.kind === "item" && <PopMenu name={t("views.otherActions", { title })} icon="more" testId="fleet-menu">{(close) => <>
          {failed && <MenuItem disabled={reader.preview === "loading"} onClick={() => { close(); reader.show(true); }}>{t("conversation.handFailure")}</MenuItem>}
          <MenuItem on={pinned} onClick={() => { close(); save(demand, "pinned", !pinned); }}>{t("views.pinToTop")}</MenuItem>
          <MenuItem on={snoozed} onClick={() => { close(); save(demand, "snoozedUntil", !snoozed); }}>{t("views.snoozeHour")}</MenuItem>
          <p className="muted fleet-menu-note">{t("views.privateMarks")}</p>
        </>}</PopMenu>}
      </div>
    </li>
  );
}

function Follows({ title, mark, threads, onOpenThread }: { title: string; mark: "running" | "unread"; threads: readonly ListedThread[]; onOpenThread(threadId: string): void }) {
  const parents = useFolderParents();
  if (threads.length === 0) return null;
  return <section aria-label={title} data-testid={`fleet-${mark}`}>
    <h2>{title} <span className="muted">{threads.length}</span></h2>
    <ul className="fleet-follows">{threads.slice(0, FOLLOW_LIMIT).map((thread) => <li key={thread.id}>
      <StatusMark mark={mark} />
      <button type="button" className="fleet-title" onClick={() => onOpenThread(thread.id)}>{thread.title}</button>
      <span className="muted">{place(thread.cwd, thread.id, parents)} · {relativeAge(thread.updatedAt, Date.now())}</span>
    </li>)}</ul>
  </section>;
}

/** 답하지 않는 저장소이다. 할 일이 없다고 보이지 않게 따로 적는다. */
function Unknown({ paths, onWorkspace }: { paths: readonly string[]; onWorkspace(path: string): void }) {
  if (paths.length === 0) return null;
  const connect = (path: string) => <button type="button" className="button" aria-label={t("views.connectTo", { folder: folderName(path) })} onClick={() => onWorkspace(path)}>{t("common.connect")}</button>;
  const [only] = paths;
  if (paths.length === 1 && only) {
    return <p className="fleet-unknown" data-testid="fleet-unknown"><Icon name="alert" size={14} /><span title={only}>{t("views.unknownItems", { folder: folderName(only) })}</span>{connect(only)}</p>;
  }
  return <details className="fleet-unknown" data-testid="fleet-unknown">
    <summary>{t("views.unknownRepositories", { count: paths.length })}</summary>
    <ul>{paths.map((path) => <li key={path}><span title={path}>{folderName(path)}</span>{connect(path)}</li>)}</ul>
  </details>;
}

export function Fleet({ workspace, onWorkspace, onOpenItem, onRefresh, ...rest }: FleetProps) {
  const folders = useDesktopStore((state) => state.folders);
  const threads = usePcThreads();
  const kernel = useDesktopStore((state) => state.kernel);
  const connected = useDesktopStore((state) => state.connection?.phase === "connected");
  const items = kernel.phase === "attached" && kernel.workspace === workspace ? kernel.attentionItems : null;
  const { reads, reading } = useFleetFeed();
  const { rows, repositories } = useFleetRows();
  // 현황판을 열 때 다른 저장소를 다시 읽는다.
  useEffect(() => refreshFleet(), []);
  const background = useMemo(() => [...new Set(folders.map((folder) => folder.cwd))].filter((path) => path !== workspace), [folders, workspace]);
  const unknown = background.filter((path) => reads.get(path) === null);
  const { checkedAt, offline, goals } = useGoalFeed();

  // 고정과 미루기는 이 기기에만 저장한다.
  const save: SavePreference = ({ kernel: owner, item }, field, on) => {
    const saved = field === "pinned" ? writeAttentionPreference(localStorage, owner, item, field, on)
      : writeAttentionPreference(localStorage, owner, item, field, on ? Date.now() + SNOOZE_MS : null);
    if (saved) preferencesChanged();
    else toast(t("views.privateMarksFailed"));
  };

  // 누르려는 순간에 줄이 바뀌지 않도록, 포인터가 목록 위에 있으면 순서를 지킨다.
  const [frozen, setFrozen] = useState<readonly string[] | null>(null);
  const [picked, setPicked] = useState<string | null>(null);
  const open = rows.filter((row) => !row.snoozed), snoozed = rows.filter((row) => row.snoozed);
  open.sort((a, b) => Number(b.pinned) - Number(a.pinned));
  if (frozen) open.sort(inOrder(frozen, (row) => row.demand.key));
  const lists = useSettledClicks(open.map((row) => row.demand.key).join());
  // 할 일의 순서는 자주 바뀐다. 거르기 단추는 이름순으로 두어 누르는 순간에 움직이지 않게 한다.
  const repos = [...new Set(open.flatMap((row) => row.demand.workspace ?? []))]
    .sort((a, b) => folderName(a).localeCompare(folderName(b)) || a.localeCompare(b));
  const repo = picked !== null && repos.includes(picked) ? picked : null;
  // 거르기는 화면 전체에 적용한다: 할 일, 미룬 일, 읽을 것, 작업 중.
  const inRepo = (row: FleetRow) => repo === null || row.demand.workspace === repo;
  const shown = open.filter(inRepo), later = snoozed.filter(inRepo);

  const [target, setTarget] = useState<{ workspace: string; kernel: string; item: AttentionItem } | null>(null);
  useEffect(() => {
    if (!target || workspace !== target.workspace || kernel.workspace !== workspace) return;
    if (kernel.phase === "failed" || !connected) { setTarget(null); toast(t("views.connectFailed")); return; }
    if (kernel.phase !== "attached" || items === null) return;
    setTarget(null);
    const current = kernel.kernel === target.kernel && items.find((each) => each.id === target.item.id && each.revision === target.item.revision);
    if (current) onOpenItem(current);
    else toast(t("views.itemChanged"));
  }, [target, workspace, kernel, items, connected, onOpenItem]);
  const connect = (path: string) => { setTarget(null); onWorkspace(path); };
  const actions: RowActions = {
    ...rest, onWorkspace: connect,
    openItem: (demand) => {
      if (demand.workspace === workspace) { onOpenItem(demand.item); return; }
      setTarget({ workspace: demand.workspace, kernel: demand.kernel, item: demand.item });
      onWorkspace(demand.workspace);
    },
  };
  const draw = (row: FleetRow) =>
    <DemandRow key={row.demand.key} row={row} attached={row.demand.workspace === workspace} save={save} actions={actions} />;
  const follows = (mark: "running" | "unread") => fleetFollows(threads.folders, threads.marks, mark).filter((thread) => repo === null || thread.cwd === repo);
  const known = new Set(repositories.map((each) => each.kernel)).size;
  // 읽지 못했거나 아직 읽지 않은 저장소가 있으면 할 일이 없다고 말하지 않는다.
  const complete = connected && !threads.claudeUnknown && (items !== null || workspace === null) && background.every((path) => reads.get(path)) && !reading;
  // 처음 쓰는 사람이다. 물을 저장소가 없으므로 커널을 말하지 않는다.
  const unused = connected && workspace === null && threads.folders.length === 0 && !threads.claudeUnknown && !goals?.length;
  const summary = unused ? t("views.fleetUnused") : open.length > 0 ? t("views.fleetOpen", { count: open.length }) : complete ? t("views.fleetNone") : known > 0 ? t("views.fleetNoneKnown") : t("views.fleetUnknown");

  return (
    <div className="fleet" data-testid="fleet">
      <div className="fleet-inner">
        <header className="fleet-header">
          <h1>{t("common.fleet")}</h1>
          <p data-testid="fleet-total"><strong>{summary}</strong>
            <span className="muted">{known > 0 && ` · ${t("views.fleetChecked", { count: known })}`}{reading && background.length > 0 && ` · ${t("common.loading")}`}</span></p>
          <span className="bar-spacer" />
          <button type="button" className="icon-button" title={t("common.refresh")} aria-label={t("common.refresh")} disabled={!connected || reading || (kernel.phase !== "attached" && background.length === 0)} onClick={() => { onRefresh(); refreshFleet(); }}><Icon name="refresh" size={15} /></button>
        </header>
        {(repos.length > 1 || repo !== null) && <div className="fleet-chips" role="group" aria-label={t("views.filterRepositories")}>
          <button type="button" aria-pressed={repo === null} onClick={() => setPicked(null)}>{t("views.allCount", { total: open.length })}</button>
          {repos.map((path) => <button key={path} type="button" title={path} aria-pressed={repo === path} onClick={() => setPicked(path)}>{folderName(path)} {open.filter((row) => row.demand.workspace === path).length}</button>)}
        </div>}
        {unused && <div className="fleet-unused" data-testid="fleet-unused">
          <p>{t("views.fleetHint")}</p>
          <button type="button" className="button" onClick={() => openNewThread()}>{t("common.newThread")}</button>
        </div>}
        {items === null && workspace !== null && <p className="fleet-unknown" role="status" data-testid="fleet-current"><Icon name="alert" size={14} /><span>{
          kernel.phase === "failed" ? t("views.kernelLost")
            : t("views.itemsUnread", { folder: folderName(workspace) })}</span></p>}
        {threads.claudeUnknown && <p className="fleet-unknown" role="status" data-testid="fleet-claude"><Icon name="alert" size={14} /><span>{t("views.claudeItemsUnread")}</span></p>}
        <Unknown paths={unknown} onWorkspace={connect} />
        {offline && <p role="status">ChatGPT · {offline}{checkedAt > 0 && ` · ${t("views.lastCheck", { time: new Date(checkedAt).toLocaleString(locale()) })}`}</p>}
        <div ref={lists} className="fleet-groups" onMouseEnter={() => setFrozen(open.map((row) => row.demand.key))} onMouseLeave={() => setFrozen(null)}>
          {FLEET_GROUPS.map((group) => {
            const members = shown.filter((row) => row.demand.group === group.id);
            return members.length > 0 && <section key={group.id} aria-label={group.title} data-fleet-group={group.id}>
              <h2>{group.title} <span className="muted">{members.length}</span></h2>
              <ul className="fleet-list">{members.map(draw)}</ul>
            </section>;
          })}
        </div>
        {later.length > 0 && <details data-testid="fleet-later"><summary>{t("views.snoozedCount", { total: later.length })}</summary><ul className="fleet-list">{later.map(draw)}</ul></details>}
        <Follows title={t("sidebar.groupRead")} mark="unread" threads={follows("unread")} onOpenThread={rest.onOpenThread} />
        <Follows title={t("sidebar.groupWorking")} mark="running" threads={follows("running")} onOpenThread={rest.onOpenThread} />
      </div>
    </div>
  );
}
