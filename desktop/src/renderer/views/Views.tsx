import { attentionKey, goalStatus, progress, type Goal } from "../session/goalControl";
import { useGoalFeed } from "../session/goalFeed";
import { useFleetAttention } from "../kernel/useFleetAttention";
import type { GatewayRequest } from "../work/notionHub";
// 대화 밖의 화면이다 (R10): 새 스레드(홈), 현황판, 검색과 명령, 단축키 목록, 알림.
import { useEffect, useMemo, useState } from "react";
import { attentionCauseText, attentionSubjectText } from "../kernel/attentionWords";
import { isAttentionPreferenceEvent, readAttentionPreference, writeAttentionPreference, type AttentionPreference, type AttentionPreferenceField } from "../kernel/attentionPreferences";
import type { AttentionItem } from "../../shared/kernel-protocol/generated";
import type { PrCreationOfferDecision, PrCreationOfferOutcome } from "../kernel/kernelConnection";
import { PrCreationOfferActions } from "../kernel/PrCreationOfferActions";


import { Icon } from "../design/icons";
import { attentionFailureTurn } from "../conversation/attentionFailure";
import { answersWithDecision, type PendingApproval } from "../conversation/approvals";
import { useDesktopStore } from "../session/desktopStore";
import { openPanel, toast, useUiStore } from "../session/uiStore";
import { StatusMark, useThreadMarks } from "../sidebar/Sidebar";
import { ATTENTION_GROUPS, attentionThreads, type AttentionThread } from "../sidebar/threadAttention";
import { folderName, relativeAge } from "../sidebar/threadStatus";
import { FleetApproval, FleetFailure, type FleetApprovalDecision, type ReadAttentionFailure } from "./FleetAttentionActions";

export { Home } from "./Home";

/** shortcut: 한 열에 최근 30개까지만 그린다. 스레드가 수천 개일 때 화면이 느려지지 않게 한다. 더 필요하면 가상 스크롤로 바꾼다. */
const FLEET_COLUMN_LIMIT = 30;

function FleetCard({ row: { thread, mark, reason }, approvals, onAnswer, onOpenThread }: {
  row: AttentionThread;
  approvals: readonly PendingApproval[];
  onAnswer: FleetApprovalDecision;
  onOpenThread(threadId: string): void;
}) {
  return (
    <div className="fleet-thread">
      <button type="button" className="fleet-card" onClick={() => onOpenThread(thread.id)} data-testid="fleet-card">
        <span className="fleet-card-title">
          <StatusMark mark={mark} />
          {thread.title}
        </span>
        {reason && <span className="fleet-card-reason">{reason}</span>}
        <span className="fleet-card-meta">
          <Icon name="folder" size={12} />
          {folderName(thread.cwd)}
          {thread.branch && (
            <>
              <Icon name="branch" size={12} />
              {thread.branch}
            </>
          )}
          <span className="bar-spacer" />
          {relativeAge(thread.updatedAt, Date.now())}
        </span>
      </button>
      {approvals.map(approval => <FleetApproval key={JSON.stringify([approval.requestId, approval.turnId, approval.itemId])}
        approval={approval} cwd={thread.cwd} onAnswer={onAnswer} />)}
    </div>
  );
}

type DecidePrCreationOffer = (item: AttentionItem, decision: PrCreationOfferDecision) => Promise<PrCreationOfferOutcome>;

function KernelAttentionList({ kernel, items, onOpenItem, workspace, onDecidePrCreationOffer, onReadFailure }: {
  kernel: string | null; items: readonly AttentionItem[] | null; onOpenItem(item: AttentionItem): void; workspace?: string;
  onDecidePrCreationOffer?: DecidePrCreationOffer; onReadFailure?: ReadAttentionFailure;
}) {
  const [, update] = useState(0);
  const [hoverOrder, setHoverOrder] = useState<readonly string[] | null>(null);
  const phase = useDesktopStore((state) => state.kernel.phase);
  const [notice, setNotice] = useState<string | null>(null);
  useEffect(() => {
    const refresh = (event: StorageEvent) => { if (isAttentionPreferenceEvent(event.key)) update(value => value + 1); };
    window.addEventListener("storage", refresh);
    const timer = window.setInterval(() => update(value => value + 1), 30_000);
    return () => { window.removeEventListener("storage", refresh); window.clearInterval(timer); };
  }, []);
  const save = <K extends AttentionPreferenceField>(item: AttentionItem, field: K, value: AttentionPreference[K]) => {
    if (!kernel || !writeAttentionPreference(localStorage, kernel, item, field, value)) setNotice("개인 정리 상태를 저장하지 못했습니다.");
    else { setNotice(null); update(revision => revision + 1); }
  };
  const rows = (kernel && items ? items.map(item => ({ item, preference: readAttentionPreference(localStorage, kernel, item) })) : [])
    .sort((a, b) => Number(b.preference.pinned) - Number(a.preference.pinned));
  if (hoverOrder) {
    const order = new Map(hoverOrder.map((id, index) => [id, index]));
    rows.sort((a, b) => (order.get(a.item.id) ?? Infinity) - (order.get(b.item.id) ?? Infinity));
  }
  const now = Date.now();
  return <section className="fleet-column" data-testid={workspace ? "repository-attention" : "kernel-attention"} data-workspace={workspace}
    onMouseEnter={() => setHoverOrder(rows.map(row => row.item.id))} onMouseLeave={() => setHoverOrder(null)}>
    <h3>{workspace ?? "현재 저장소"} · 커널 확인 필요 <span className="muted">{items?.length ?? "—"}</span></h3>
    <p className="muted">읽음·미루기·고정은 이 기기의 개인 표시 설정입니다. 응답을 대신하지 않습니다.</p>
    {notice && <p role="status">{notice}</p>}
    {items === null && <p className="muted fleet-empty">{workspace ? "이 저장소의 응답 필요 항목은 확인되지 않았습니다." : phase === "idle" ? "연결된 저장소 커널이 없습니다." : phase === "failed" ? "저장소 커널 연결이 끊겼습니다. 현재 항목은 알 수 없습니다." : "커널 확인 항목을 아직 읽지 못했습니다."}</p>}
    {items?.length === 0 && <p className="muted fleet-empty">없음</p>}
    {rows.map(({ item, preference }) => {
      const snoozed = preference.snoozedUntil !== null && preference.snoozedUntil > now;
      return <div key={item.id} className="fleet-card">
        <button type="button" className="fleet-card" onClick={() => onOpenItem(item)}>
          <span className="fleet-card-title">{item.summary}</span>
          <span className="fleet-card-meta">{attentionSubjectText(item.subject.kind)} · {preference.read ? "읽음" : "안 읽음"}{snoozed ? " · 미룸" : ""}</span>
          <span className="muted">{attentionCauseText(item.cause)}</span>
        </button>
        {/* 결정은 붙은 커널에만 보낸다. 다른 저장소의 항목은 그 저장소를 연 뒤에 정한다. */}
        {item.cause === "pr_creation_offered" && onDecidePrCreationOffer && <PrCreationOfferActions item={item} onDecide={onDecidePrCreationOffer} />}
        {onReadFailure && attentionFailureTurn(item) && <FleetFailure key={item.revision} item={item} read={onReadFailure} />}
        <div className="fleet-card-meta">
          <button type="button" className="button" onClick={() => save(item, "read", !preference.read)}>{preference.read ? "안 읽음" : "읽음"}</button>
          <button type="button" className="button" onClick={() => save(item, "pinned", !preference.pinned)}>{preference.pinned ? "고정 해제" : "고정"}</button>
          <button type="button" className="button" onClick={() => save(item, "snoozedUntil", snoozed ? null : now + 60 * 60 * 1000)}>{snoozed ? "미루기 해제" : "1시간 미루기"}</button>
        </div>
      </div>;
    })}
  </section>;
}

export function Fleet({ onOpenGoal, onOpenThread, onOpenItem, workspace, onWorkspace, request, onDecidePrCreationOffer, onAnswerApproval, onReadFailure }: {
  onOpenThread(threadId: string): void; onOpenItem(item: AttentionItem): void; workspace: string | null;
  onWorkspace(path: string): void; request: GatewayRequest; onDecidePrCreationOffer?: DecidePrCreationOffer;
  onOpenGoal(goal: Goal): void;
  onAnswerApproval: FleetApprovalDecision; onReadFailure: ReadAttentionFailure;
}) {
  const folders = useDesktopStore((state) => state.folders);
  const marks = useThreadMarks();
  const kernel = useDesktopStore((state) => state.kernel);
  const items = kernel.phase === "attached" && kernel.workspace === workspace ? kernel.attentionItems : null;
  const connected = useDesktopStore(state => state.connection?.phase === "connected");
  const [all, setAll] = useState(false);
  const [refresh, setRefresh] = useState(0);
  const background = [...new Set(folders.map(folder => folder.cwd))].filter(path => path !== workspace);
  const reads = useFleetAttention(all ? background : [], request, connected, refresh);
  const visibleKernelCount = (items?.length ?? 0)
    + (all ? background.reduce((count, path) => count + (reads.get(path)?.items.length ?? 0), 0) : 0);
  const known = new Map<string, number>();
  if (items && kernel.kernel) known.set(kernel.kernel, items.length);
  let unknown = workspace && items === null ? 1 : 0;
  for (const path of background) {
    const row = reads.get(path);
    if (!row) unknown++;
    else if (!known.has(row.kernel)) known.set(row.kernel, row.items.length);
  }
  const [target, setTarget] = useState<{workspace:string; kernel:string; item:AttentionItem} | null>(null);
  useEffect(() => {
    if (!target || workspace !== target.workspace || kernel.workspace !== workspace) return;
    if (kernel.phase === "failed" || !connected) { setTarget(null); toast("대상 저장소에 연결하지 못했습니다."); return; }
    if (kernel.phase !== "attached" || items === null) return;
    setTarget(null);
    const current = kernel.kernel === target.kernel && items.find(candidate => candidate.id === target.item.id && candidate.revision === target.item.revision);
    if (current) onOpenItem(current);
    else toast("해당 저장소의 응답 필요 항목이 변경되었습니다.");
  }, [target, workspace, kernel, items, connected, onOpenItem]);
  const authoritative = useMemo(() => new Set((items ?? []).filter(item => item.subject.kind === "thread").map(item => item.subject.id)), [items]);
  const { goals, checkedAt, offline } = useGoalFeed();
  const waiting = goals?.filter(goal => attentionKey(goal)) ?? [];
  const threads = useMemo(() => attentionThreads(folders, marks, items ?? []), [folders, marks, items]);
  const approvalsByThread = useMemo(() => {
    const grouped = new Map<string, PendingApproval[]>();
    for (const approval of marks.pendingApprovals) {
      if (!answersWithDecision(approval.kind)) continue;
      const group = grouped.get(approval.threadId) ?? [];
      group.push(approval);
      grouped.set(approval.threadId, group);
    }
    return grouped;
  }, [marks.pendingApprovals]);
  return (
    <div className="fleet" data-testid="fleet">
      <header className="fleet-header">
        <h1>현황판</h1>
        <span className="muted">모든 작업 폴더의 스레드를 상태별로 봅니다.</span>
        <label>확인할 저장소
          <select value={workspace ?? ""} onChange={event => { setTarget(null); onWorkspace(event.currentTarget.value); }} data-testid="attention-workspace">
            {!workspace && <option value="" disabled>저장소를 선택하세요</option>}
            {[...new Set([...(workspace ? [workspace] : []), ...folders.map(folder => folder.cwd)])].map(path => <option key={path} value={path}>{path}</option>)}
          </select>
        </label>
        <button type="button" className="button" aria-pressed={all} onClick={() => setAll(!all)}>모든 저장소 확인</button>
        {all && <>
          <button type="button" className="button" onClick={() => setRefresh(n => n + 1)}>다른 저장소 새로 고침</button>
          <p data-testid="fleet-attention-total">확인된 응답 필요 {Array.from(known.values()).reduce((a,b) => a+b,0)}개 · 미확인 폴더 {unknown}개</p>
        </>}
      </header>
      <div className="fleet-columns">
        {ATTENTION_GROUPS.map((column) => {
          // A user turn can share its thread with an older kernel demand. Without the same
          // turn/request identity only its generic idle card is redundant, not an activity mark.
          const columnItems = threads.filter((item) => column.id === item.group
            && !((item.mark === "idle" || item.mark === "failed") && item.thread.cwd === workspace && authoritative.has(item.thread.id)));
          const count = columnItems.length + (column.id === "mine" ? visibleKernelCount + waiting.length : 0);
          return (
            <section key={column.id} className="fleet-column" data-fleet-group={column.id}>
              <h3>
                {column.title} <span className="muted">{count}</span>
              </h3>
              {column.id === "mine" && <>
                {offline && <p role="status">ChatGPT · {offline}
                  {checkedAt > 0 && " · 마지막 확인 " + new Date(checkedAt).toLocaleString()}</p>}
                {waiting.map(goal => <div key={goal.id} className="fleet-thread">
                  <button type="button" className="fleet-card" data-testid="fleet-goal" onClick={() => onOpenGoal(goal)}>
                    <span className="fleet-card-title">{goal.goal}</span>
                    <span className="fleet-card-reason">{goalStatus(goal)}</span>
                    <span className="fleet-card-meta">{goal.host} · {progress(goal).percent}% · 대화 열기</span>
                  </button>
                </div>)}
                <KernelAttentionList key={kernel.kernel} kernel={kernel.kernel} items={items} onOpenItem={onOpenItem}
                  onDecidePrCreationOffer={onDecidePrCreationOffer} onReadFailure={onReadFailure} />
                {all && background.map(path => {
                  const row = reads.get(path);
                  return <KernelAttentionList key={JSON.stringify([path,row?.kernel])} workspace={path} kernel={row?.kernel ?? null} items={row?.items ?? null}
                    onOpenItem={item => { if (row) { setTarget({workspace:path,kernel:row.kernel,item}); onWorkspace(path); } }} />;
                })}
              </>}
              {columnItems.slice(0, FLEET_COLUMN_LIMIT).map((item) => (
                <FleetCard key={item.thread.id} row={item} approvals={approvalsByThread.get(item.thread.id) ?? []}
                  onAnswer={onAnswerApproval} onOpenThread={onOpenThread} />
              ))}
              {columnItems.length === 0 && column.id !== "mine" && <p className="muted fleet-empty">없음</p>}
            </section>
          );
        })}
      </div>
    </div>
  );
}

/** 확대 값을 바꾼 직후에 배율을 잠깐 보인다 (plan 26 Z2). */
export function ZoomNotice() {
  const text = useUiStore((state) => state.zoomNotice);
  if (text === null) return null;
  return (
    <div className="zoom-notice" role="status" data-testid="zoom-notice">
      {text}
    </div>
  );
}

export function Toasts() {
  const toasts = useUiStore((state) => state.toasts);
  return (
    <div className="toasts" aria-live="polite">
      {toasts.map((item) => (
        <div key={item.id} className="toast">
          {item.text}
        </div>
      ))}
    </div>
  );
}


export { CommandPalette, commandHandlers, ShortcutsDialog, useShortcuts } from "./CommandViews";
