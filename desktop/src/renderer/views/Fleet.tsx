// 현황판이다 (plan 53): 모든 저장소에서 내가 할 일을 급한 순서로 한 목록에 놓고, 그 자리에서 끝내거나 해당 화면을 연다.
import { useEffect, useMemo, useState, type ReactNode } from "react";

import type { AttentionItem } from "../../shared/kernel-protocol/generated";
import { attentionFailureTurn } from "../conversation/attentionFailure";
import { APPROVAL_TITLE } from "../conversation/ApprovalPrompt";
import { Icon } from "../design/icons";
import { MenuItem, PopMenu } from "../design/PopMenu";
import { isAttentionPreferenceEvent, readAttentionPreference, writeAttentionPreference } from "../kernel/attentionPreferences";
import { attentionCauseText } from "../kernel/attentionWords";
import { FLEET_GROUPS, fleetDemands, fleetFollows, type FleetDemand, type RepositoryItems } from "../kernel/fleetDemands";
import type { PrCreationOfferDecision, PrCreationOfferOutcome } from "../kernel/kernelConnection";
import { PrCreationOfferActions } from "../kernel/PrCreationOfferActions";
import { useFleetAttention } from "../kernel/useFleetAttention";
import { useDesktopStore } from "../session/desktopStore";
import { goalStatus, progress, type Goal } from "../session/goalControl";
import { useGoalFeed } from "../session/goalFeed";
import { toast } from "../session/uiStore";
import { StatusMark, useThreadMarks } from "../sidebar/Sidebar";
import { folderName, relativeAge, type ListedThread } from "../sidebar/threadStatus";
import type { GatewayRequest } from "../work/notionHub";
import { FleetApproval, FleetFailure, useFailureReader, type FleetApprovalDecision, type ReadAttentionFailure } from "./FleetAttentionActions";

/** shortcut: 작업 중과 읽을 것은 최근 30개까지만 그린다. 스레드가 수천 개일 때 화면이 느려지지 않게 한다. */
const FOLLOW_LIMIT = 30;
const SNOOZE_MS = 60 * 60 * 1000;

const OPEN: Record<AttentionItem["subject"]["kind"], string> = {
  thread: "대화 열기", task: "작업 열기", pull_request: "PR 확인 열기", issue_decision: "이슈 열기", repository: "계획 열기",
};

interface FleetProps {
  onOpenThread(threadId: string): void;
  onOpenItem(item: AttentionItem): void;
  onOpenGoal(goal: Goal): void;
  workspace: string | null;
  onWorkspace(path: string): void;
  request: GatewayRequest;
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
interface Personal { pinned: boolean; snoozed: boolean }
type SavePreference = (demand: Extract<FleetDemand, { kind: "item" }>, field: "pinned" | "snoozedUntil", on: boolean) => void;

const PLAIN: Personal = { pinned: false, snoozed: false };
function personal(demand: FleetDemand, now: number): Personal {
  if (demand.kind !== "item") return PLAIN;
  const { pinned, snoozedUntil } = readAttentionPreference(localStorage, demand.kernel, demand.item);
  return { pinned, snoozed: snoozedUntil !== null && snoozedUntil > now };
}

function words(demand: FleetDemand): { title: string; text: string } {
  switch (demand.kind) {
    case "item": return { title: demand.item.summary, text: attentionCauseText(demand.item.cause) };
    case "approval": return { title: demand.thread.title, text: APPROVAL_TITLE[demand.approval.kind] };
    case "question": return { title: demand.thread.title, text: "대화가 답을 기다립니다." };
    case "failure": return { title: demand.thread.title, text: attentionCauseText("turn_failed") };
    case "goal": return { title: demand.goal.goal, text: `${goalStatus(demand.goal)} · ${progress(demand.goal).percent}%` };
  }
}

/** 저장소, 대화, 지난 시간이다. 커널이 시각을 주지 않은 것에는 적지 않는다. */
function where(demand: FleetDemand, title: string): string[] {
  if (demand.kind === "goal") return [demand.goal.host];
  const at = demand.kind === "item" ? Date.parse(demand.item.updated_at ?? "") / 1000 : demand.thread.updatedAt;
  const age = relativeAge(at, Date.now());
  return [folderName(demand.workspace), demand.thread && demand.thread.title !== title ? demand.thread.title : "", Number.isFinite(at) ? (age === "방금" ? age : `${age} 전`) : ""].filter(Boolean);
}

function DemandRow({ demand, attached, mine, save, actions }: {
  demand: FleetDemand; attached: boolean; mine: Personal; save: SavePreference; actions: RowActions;
}) {
  const failed = demand.kind === "item" && attached && attentionFailureTurn(demand.item) !== null ? demand.item : null;
  const reader = useFailureReader(failed, actions.onReadFailure);
  const { title, text } = words(demand);
  const open = () => demand.kind === "item" ? actions.openItem(demand) : demand.kind === "goal" ? actions.onOpenGoal(demand.goal) : actions.onOpenThread(demand.thread.id);
  const button = (label: string, run: () => void) => <button type="button" className="button" onClick={run}>{label}</button>;
  let main: ReactNode;
  if (demand.kind === "approval") {
    main = <>
      <button type="button" className="button primary" onClick={() => actions.onAnswerApproval(demand.approval, "accept")}>허용</button>
      {button("거부", () => actions.onAnswerApproval(demand.approval, "decline"))}
    </>;
  } else if (demand.kind === "item" && demand.item.cause === "pr_creation_offered") {
    // 결정은 연결된 커널에만 보낸다. 다른 저장소의 제안은 그 저장소에 연결한 뒤에 정한다.
    main = attached ? <PrCreationOfferActions item={demand.item} onDecide={actions.onDecidePrCreationOffer} /> : button("이 저장소에 연결", () => actions.onWorkspace(demand.workspace));
  } else main = button(demand.kind === "item" ? OPEN[demand.item.subject.kind] : demand.kind === "goal" ? "목표 열기" : "대화 열기", open);
  return (
    <li className="fleet-row" data-testid={demand.kind === "goal" ? "fleet-goal" : "fleet-row"} data-group={demand.group} data-workspace={demand.workspace ?? undefined}>
      <span className="fleet-dot" aria-hidden />
      <div className="fleet-text">
        <button type="button" className="fleet-title" onClick={open}>{title}</button>
        <p title={demand.workspace ?? undefined}>{[mine.pinned && "고정", text.replace(/\.$/, ""), ...where(demand, title)].filter(Boolean).join(" · ")}</p>
        {demand.kind === "approval" && <FleetApproval approval={demand.approval} cwd={demand.thread.cwd} />}
        {failed && <FleetFailure reader={reader} />}
      </div>
      <div className="fleet-actions">
        {main}
        {demand.kind === "item" && <PopMenu name={`${title}, 다른 동작`} icon="more" testId="fleet-menu">{(close) => <>
          {failed && <MenuItem disabled={reader.preview === "loading"} onClick={() => { close(); reader.show(true); }}>실패 기록 넘기기</MenuItem>}
          <MenuItem on={mine.pinned} onClick={() => { close(); save(demand, "pinned", !mine.pinned); }}>맨 위에 고정</MenuItem>
          <MenuItem on={mine.snoozed} onClick={() => { close(); save(demand, "snoozedUntil", !mine.snoozed); }}>1시간 미루기</MenuItem>
          <p className="muted fleet-menu-note">고정과 미루기는 이 기기의 표시만 바꿉니다. 답을 보내지 않습니다.</p>
        </>}</PopMenu>}
      </div>
    </li>
  );
}

function Follows({ title, mark, threads, onOpenThread }: { title: string; mark: "running" | "unread"; threads: readonly ListedThread[]; onOpenThread(threadId: string): void }) {
  if (threads.length === 0) return null;
  return <section aria-label={title} data-testid={`fleet-${mark}`}>
    <h2>{title} <span className="muted">{threads.length}</span></h2>
    <ul className="fleet-follows">{threads.slice(0, FOLLOW_LIMIT).map((thread) => <li key={thread.id}>
      <StatusMark mark={mark} />
      <button type="button" className="fleet-title" onClick={() => onOpenThread(thread.id)}>{thread.title}</button>
      <span className="muted">{folderName(thread.cwd)} · {relativeAge(thread.updatedAt, Date.now())}</span>
    </li>)}</ul>
  </section>;
}

/** 답하지 않는 저장소이다. 할 일이 없다고 보이지 않게 따로 적는다. */
function Unknown({ paths, onWorkspace }: { paths: readonly string[]; onWorkspace(path: string): void }) {
  if (paths.length === 0) return null;
  const connect = (path: string) => <button type="button" className="button" aria-label={`${folderName(path)} 에 연결`} onClick={() => onWorkspace(path)}>연결</button>;
  const [only] = paths;
  if (paths.length === 1 && only) {
    return <p className="fleet-unknown" data-testid="fleet-unknown"><Icon name="alert" size={14} /><span title={only}>{folderName(only)} 의 할 일은 모릅니다. 커널이 답하지 않습니다.</span>{connect(only)}</p>;
  }
  return <details className="fleet-unknown" data-testid="fleet-unknown">
    <summary>저장소 {paths.length}개의 할 일은 모릅니다. 커널이 답하지 않습니다.</summary>
    <ul>{paths.map((path) => <li key={path}><span title={path}>{folderName(path)}</span>{connect(path)}</li>)}</ul>
  </details>;
}

export function Fleet({ workspace, onWorkspace, request, onOpenItem, onRefresh, ...rest }: FleetProps) {
  const folders = useDesktopStore((state) => state.folders);
  const marks = useThreadMarks();
  const kernel = useDesktopStore((state) => state.kernel);
  const connected = useDesktopStore((state) => state.connection?.phase === "connected");
  const items = kernel.phase === "attached" && kernel.workspace === workspace ? kernel.attentionItems : null;
  const [refresh, setRefresh] = useState(0);
  const background = useMemo(() => [...new Set(folders.map((folder) => folder.cwd))].filter((path) => path !== workspace), [folders, workspace]);
  const { reads, reading } = useFleetAttention(background, request, connected, refresh);
  const repositories = useMemo<RepositoryItems[]>(() => [
    ...(workspace && kernel.kernel && items ? [{ workspace, kernel: kernel.kernel, items }] : []),
    ...background.flatMap((path) => { const read = reads.get(path); return read ? [{ ...read, workspace: path }] : []; }),
  ], [workspace, kernel.kernel, items, background, reads]);
  const unknown = background.filter((path) => reads.get(path) === null);

  const { goals, checkedAt, offline } = useGoalFeed();
  const all = useMemo(() => fleetDemands({ folders, marks, goals: goals ?? [], repositories }), [folders, marks, goals, repositories]);

  // 고정과 미루기는 이 기기에만 저장한다. 다른 창이 바꾸거나 미룬 시간이 지나면 다시 그린다.
  const [, redraw] = useState(0);
  useEffect(() => {
    const changed = (event: StorageEvent) => { if (isAttentionPreferenceEvent(event.key)) redraw((value) => value + 1); };
    window.addEventListener("storage", changed);
    const timer = window.setInterval(() => redraw((value) => value + 1), 30_000);
    return () => { window.removeEventListener("storage", changed); window.clearInterval(timer); };
  }, []);
  const save: SavePreference = ({ kernel: owner, item }, field, on) => {
    const saved = field === "pinned" ? writeAttentionPreference(localStorage, owner, item, field, on)
      : writeAttentionPreference(localStorage, owner, item, field, on ? Date.now() + SNOOZE_MS : null);
    if (saved) redraw((value) => value + 1);
    else toast("개인 정리 상태를 저장하지 못했습니다.");
  };

  // 누르려는 순간에 줄이 바뀌지 않도록, 포인터가 목록 위에 있으면 순서를 지킨다.
  const [frozen, setFrozen] = useState<readonly string[] | null>(null);
  const [picked, setPicked] = useState<string | null>(null);
  const now = Date.now();
  const rows = all.map((demand) => ({ demand, mine: personal(demand, now) }));
  const open = rows.filter((row) => !row.mine.snoozed), snoozed = rows.filter((row) => row.mine.snoozed);
  open.sort((a, b) => Number(b.mine.pinned) - Number(a.mine.pinned));
  if (frozen) open.sort((a, b) => place(frozen, a.demand.key) - place(frozen, b.demand.key));
  const repos = [...new Set(open.flatMap((row) => row.demand.workspace ?? []))];
  const repo = picked !== null && repos.includes(picked) ? picked : null;
  // 거르기는 화면 전체에 적용한다: 할 일, 미룬 일, 읽을 것, 작업 중.
  const inRepo = (row: (typeof rows)[number]) => repo === null || row.demand.workspace === repo;
  const shown = open.filter(inRepo), later = snoozed.filter(inRepo);

  const [target, setTarget] = useState<{ workspace: string; kernel: string; item: AttentionItem } | null>(null);
  useEffect(() => {
    if (!target || workspace !== target.workspace || kernel.workspace !== workspace) return;
    if (kernel.phase === "failed" || !connected) { setTarget(null); toast("대상 저장소에 연결하지 못했습니다."); return; }
    if (kernel.phase !== "attached" || items === null) return;
    setTarget(null);
    const current = kernel.kernel === target.kernel && items.find((each) => each.id === target.item.id && each.revision === target.item.revision);
    if (current) onOpenItem(current);
    else toast("해당 저장소의 응답 필요 항목이 변경되었습니다.");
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
  const draw = ({ demand, mine }: (typeof rows)[number]) =>
    <DemandRow key={demand.key} demand={demand} attached={demand.workspace === workspace} mine={mine} save={save} actions={actions} />;
  const follows = (mark: "running" | "unread") => fleetFollows(folders, marks, mark).filter((thread) => repo === null || thread.cwd === repo);
  const known = new Set(repositories.map((each) => each.kernel)).size;
  // 읽지 못한 저장소가 있으면 할 일이 없다고 말하지 않는다.
  const complete = connected && items !== null && unknown.length === 0 && !reading;
  const summary = open.length > 0 ? `할 일 ${open.length}개` : complete ? "지금 할 일이 없습니다" : known > 0 ? "확인한 저장소에는 할 일이 없습니다" : "할 일을 아직 모릅니다";

  return (
    <div className="fleet" data-testid="fleet">
      <div className="fleet-inner">
        <header className="fleet-header">
          <h1>현황판</h1>
          <p data-testid="fleet-total"><strong>{summary}</strong>
            <span className="muted"> · 저장소 {known}개를 확인했습니다{reading && background.length > 0 ? " · 읽는 중…" : ""}</span></p>
          <span className="bar-spacer" />
          <button type="button" className="icon-button" title="새로 고침" aria-label="새로 고침" disabled={!connected || reading || (kernel.phase !== "attached" && background.length === 0)} onClick={() => { onRefresh(); setRefresh((value) => value + 1); }}><Icon name="refresh" size={15} /></button>
        </header>
        {(repos.length > 1 || repo !== null) && <div className="fleet-chips" role="group" aria-label="저장소로 거르기">
          <button type="button" aria-pressed={repo === null} onClick={() => setPicked(null)}>전체 {open.length}</button>
          {repos.map((path) => <button key={path} type="button" title={path} aria-pressed={repo === path} onClick={() => setPicked(path)}>{folderName(path)} {open.filter((row) => row.demand.workspace === path).length}</button>)}
        </div>}
        {items === null && <p className="fleet-unknown" role="status" data-testid="fleet-current"><Icon name="alert" size={14} /><span>{
          kernel.phase === "idle" ? "연결된 저장소 커널이 없습니다." : kernel.phase === "failed" ? "저장소 커널 연결이 끊겼습니다. 현재 항목은 알 수 없습니다."
            : `${workspace ? folderName(workspace) + " 의 " : ""}확인 항목을 아직 읽지 못했습니다.`}</span></p>}
        <Unknown paths={unknown} onWorkspace={connect} />
        {offline && <p role="status">ChatGPT · {offline}{checkedAt > 0 && " · 마지막 확인 " + new Date(checkedAt).toLocaleString()}</p>}
        <div className="fleet-groups" onMouseEnter={() => setFrozen(open.map((row) => row.demand.key))} onMouseLeave={() => setFrozen(null)}>
          {FLEET_GROUPS.map((group) => {
            const members = shown.filter((row) => row.demand.group === group.id);
            return members.length > 0 && <section key={group.id} aria-label={group.title} data-fleet-group={group.id}>
              <h2>{group.title} <span className="muted">{members.length}</span></h2>
              <ul className="fleet-list">{members.map(draw)}</ul>
            </section>;
          })}
        </div>
        {later.length > 0 && <details data-testid="fleet-later"><summary>미룬 일 {later.length}</summary><ul className="fleet-list">{later.map(draw)}</ul></details>}
        <Follows title="읽을 것" mark="unread" threads={follows("unread")} onOpenThread={rest.onOpenThread} />
        <Follows title="작업 중" mark="running" threads={follows("running")} onOpenThread={rest.onOpenThread} />
      </div>
    </div>
  );
}

/** 새로 온 줄은 마지막에 놓는다. */
function place(order: readonly string[], key: string): number {
  const index = order.indexOf(key);
  return index < 0 ? order.length : index;
}
