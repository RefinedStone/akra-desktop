import { useFleetAttention } from "../kernel/useFleetAttention";
import type { GatewayRequest } from "../work/notionHub";
// 대화 밖의 화면이다 (R10): 새 스레드(홈), 현황판, 검색과 명령, 단축키 목록, 알림.
import { useEffect, useMemo, useState } from "react";
import { isAttentionPreferenceEvent, readAttentionPreference, writeAttentionPreference, type AttentionPreference, type AttentionPreferenceField } from "../kernel/attentionPreferences";
import type { AttentionItem } from "../../shared/kernel-protocol/generated";
import type { PrCreationOfferDecision, PrCreationOfferOutcome } from "../kernel/kernelConnection";
import { PrCreationOfferActions } from "../kernel/PrCreationOfferActions";


import { Icon } from "../design/icons";
import { useDesktopStore } from "../session/desktopStore";
import { openPanel, toast, useUiStore } from "../session/uiStore";
import { StatusMark, useThreadMarks } from "../sidebar/Sidebar";
import { allThreads, folderName, type ListedThread, relativeAge, threadMark, type ThreadMark } from "../sidebar/threadStatus";

export { Home } from "./Home";

const FLEET_COLUMNS: { title: string; marks: ThreadMark[]; hint: string }[] = [
  // 턴 실패는 위의 커널 확인 항목이 알린다 (#2818). 이 열은 승인 대기만 센다.
  { title: "확인 필요", marks: ["approval"], hint: "승인을 기다립니다" },
  { title: "진행 중", marks: ["running"], hint: "에이전트가 작업합니다" },
  { title: "읽지 않음", marks: ["unread"], hint: "끝났고 아직 보지 않았습니다" },
  { title: "최근", marks: ["failed", "idle"], hint: "본 스레드입니다" },
];
/** shortcut: 한 열에 최근 30개까지만 그린다. 스레드가 수천 개일 때 화면이 느려지지 않게 한다. 더 필요하면 가상 스크롤로 바꾼다. */
const FLEET_COLUMN_LIMIT = 30;

function FleetCard({ thread, mark, onOpenThread }: { thread: ListedThread; mark: ThreadMark; onOpenThread(threadId: string): void }) {
  return (
    <button type="button" className="fleet-card" onClick={() => onOpenThread(thread.id)} data-testid="fleet-card">
      <span className="fleet-card-title">
        <StatusMark mark={mark} />
        {thread.title}
      </span>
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
  );
}

type DecidePrCreationOffer = (item: AttentionItem, decision: PrCreationOfferDecision) => Promise<PrCreationOfferOutcome>;

function KernelAttentionList({ kernel, items, onOpenItem, workspace, onDecidePrCreationOffer }: { kernel: string | null; items: readonly AttentionItem[] | null; onOpenItem(item: AttentionItem): void; workspace?: string; onDecidePrCreationOffer?: DecidePrCreationOffer }) {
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
          <span className="fleet-card-meta">{item.cause} · {item.subject.kind} · {preference.read ? "읽음" : "안 읽음"}{snoozed ? " · 미룸" : ""}</span>
          <span className="muted">{item.next.map(step => "name" in step ? step.name : step.step).join(" → ")}</span>
        </button>
        {/* 결정은 붙은 커널에만 보낸다. 다른 저장소의 항목은 그 저장소를 연 뒤에 정한다. */}
        {item.cause === "pr_creation_offered" && onDecidePrCreationOffer && <PrCreationOfferActions item={item} onDecide={onDecidePrCreationOffer} />}
        <div className="fleet-card-meta">
          <button type="button" className="button" onClick={() => save(item, "read", !preference.read)}>{preference.read ? "안 읽음" : "읽음"}</button>
          <button type="button" className="button" onClick={() => save(item, "pinned", !preference.pinned)}>{preference.pinned ? "고정 해제" : "고정"}</button>
          <button type="button" className="button" onClick={() => save(item, "snoozedUntil", snoozed ? null : now + 60 * 60 * 1000)}>{snoozed ? "미루기 해제" : "1시간 미루기"}</button>
        </div>
      </div>;
    })}
  </section>;
}

export function Fleet({ onOpenThread, onOpenItem, workspace, onWorkspace, request, onDecidePrCreationOffer }: { onOpenThread(threadId: string): void; onOpenItem(item: AttentionItem): void; workspace: string | null; onWorkspace(path: string): void; request: GatewayRequest; onDecidePrCreationOffer?: DecidePrCreationOffer }) {
  const folders = useDesktopStore((state) => state.folders);
  const marks = useThreadMarks();
  const kernel = useDesktopStore((state) => state.kernel);
  const items = kernel.phase === "attached" && kernel.workspace === workspace ? kernel.attentionItems : null;
  const connected = useDesktopStore(state => state.connection?.phase === "connected");
  const [all, setAll] = useState(false);
  const [refresh, setRefresh] = useState(0);
  const background = [...new Set(folders.map(folder => folder.cwd))].filter(path => path !== workspace);
  const reads = useFleetAttention(all ? background : [], request, connected, refresh);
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
  const threads = useMemo(() => allThreads(folders).map((thread) => ({ thread, mark: threadMark(thread, marks) })), [folders, marks]);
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
        <button type="button" aria-pressed={all} onClick={() => setAll(!all)}>모든 저장소 확인</button>
        {all && <>
          <button type="button" onClick={() => setRefresh(n => n + 1)}>다른 저장소 새로 읽기</button>
          <p data-testid="fleet-attention-total">확인된 응답 필요 {Array.from(known.values()).reduce((a,b) => a+b,0)}개 · 미확인 폴더 {unknown}개</p>
        </>}
      </header>
      <KernelAttentionList key={kernel.kernel} kernel={kernel.kernel} items={items} onOpenItem={onOpenItem} onDecidePrCreationOffer={onDecidePrCreationOffer} />
      {all && background.map(path => {
        const row = reads.get(path);
        return <KernelAttentionList key={JSON.stringify([path,row?.kernel])} workspace={path} kernel={row?.kernel ?? null} items={row?.items ?? null}
          onOpenItem={item => { if (row) { setTarget({workspace:path,kernel:row.kernel,item}); onWorkspace(path); } }} />;
      })}
      <div className="fleet-columns">
        {FLEET_COLUMNS.map((column) => {
          // A user turn can share its thread with an older kernel demand. Without the same
          // turn/request identity only its generic idle card is redundant, not an activity mark.
          const columnItems = threads.filter((item) => column.marks.includes(item.mark)
            && !((item.mark === "idle" || item.mark === "failed") && item.thread.cwd === workspace && authoritative.has(item.thread.id)));
          return (
            <section key={column.title} className="fleet-column">
              <h3 title={column.hint}>
                {column.title} <span className="muted">{columnItems.length}</span>
              </h3>
              {columnItems.slice(0, FLEET_COLUMN_LIMIT).map((item) => (
                <FleetCard key={item.thread.id} thread={item.thread} mark={item.mark} onOpenThread={onOpenThread} />
              ))}
              {columnItems.length === 0 && <p className="muted fleet-empty">없음</p>}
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
