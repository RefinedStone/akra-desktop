import { useEffect, useLayoutEffect, useRef, type RefObject } from "react";
import { create } from "zustand";
import { CHATGPT_POC_HOST, type DesktopSession } from "./desktopSession";
import { remoteHostStore } from "./desktopStore";
import { attentionNotices, type Goal, type GoalCommand } from "./goalControl";
import { toast } from "./uiStore";
import type { ImageAttachment } from "../conversation/imageAttachments";

interface Snapshot {
  returnImages: { key: string; images: ImageAttachment[] } | null;
  goals: Goal[] | null;
  checkedAt: number;
  offline: string;
  busy: boolean;
  editing: string | null;
  returnTo: { from: string; to: string } | null;
  target: { threadId: string; id: string } | null;
}

const initial: Snapshot = { goals: null, checkedAt: 0, offline: "", busy: false, editing: null, returnTo: null, returnImages: null, target: null };
export const useGoalFeed = create<Snapshot>(() => initial);

export function refreshGoals() {
  active?.refresh();
}

export function revealGoal({ threadId, id }: Goal, from?: string) {
  useGoalFeed.setState({
    editing: null, target: { threadId, id },
    returnTo: from && from !== threadId ? { from, to: threadId } : null,
  });
}

/** 변경을 알리지 않는 이전 Gateway 에서 목록을 읽는 주기이다. */
const POLL_MS = { shown: 4_000, hidden: 15_000 };
/** 변경을 알리는 Gateway 에서 놓친 알림과, 알림이 없는 실행 자리 변화를 찾는 주기이다. */
const SAFETY_MS = 15_000;

/** `stale`: 마지막 읽기를 시작한 뒤에 바뀌었다. */
type Binding = { session: DesktopSession; epoch: number; stale: boolean; refresh(): void };
let active: Binding | null = null;

export async function changeGoal(session: DesktopSession, input: GoalCommand) {
  const binding = active;
  const { busy, offline, goals } = useGoalFeed.getState();
  if (binding?.session !== session || busy || offline || !goals) throw new Error("목표 상태를 다시 확인하세요.");
  ++binding.epoch;
  useGoalFeed.setState({ busy: true });
  try {
    const result = await session.goalControl(input);
    if (binding !== active) throw new Error("연결이 변경되었습니다. 목표 상태를 다시 확인하세요.");
    useGoalFeed.setState({ goals: result, checkedAt: Date.now() });
    return result;
  } finally {
    if (binding === active) {
      useGoalFeed.setState({ busy: false });
      if (binding.stale) binding.refresh();
    }
  }
}

/** 목표 목록을 읽고, 바뀌었다는 알림이 오면 다시 읽는다. 돌려준 함수를 부르면 멈춘다. */
export function observeGoals(session: DesktopSession, shown: () => boolean): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let reading = false;
  let announced = false;
  const binding: Binding = { session, epoch: 0, stale: false, refresh };
  active = binding;
  const period = () => announced && !useGoalFeed.getState().offline ? SAFETY_MS : shown() ? POLL_MS.shown : POLL_MS.hidden;
  async function refresh() {
    if (binding !== active || reading) return;
    clearTimeout(timer);
    const before = binding.epoch;
    reading = true;
    try {
      if (useGoalFeed.getState().busy) return;
      binding.stale = false;
      const value = await binding.session.goalControl({ action: "list" });
      if (binding !== active || before !== binding.epoch) return;
      useGoalFeed.setState({ goals: value, checkedAt: Date.now(), offline: "" });
      const showNotices = () => {
        if (binding === active && before === binding.epoch) for (const message of noticesFor(value)) toast(message);
      };
      if (navigator.locks) void navigator.locks.request(attentionStorageKey, showNotices).catch(showNotices);
      else showNotices();
    } catch (cause) {
      if (binding === active && before === binding.epoch) useGoalFeed.setState({ offline: cause instanceof Error ? cause.message : String(cause) });
    } finally {
      reading = false;
      if (binding === active) {
        if (binding.stale && !useGoalFeed.getState().busy) void refresh();
        else timer = setTimeout(refresh, period());
      }
    }
  }
  const stopListening = session.onGoalsChanged(() => { binding.stale = true; void refresh(); });
  void session.announcesGoalChanges().then(value => { announced = value; });
  useGoalFeed.setState({ busy: false });
  void refresh();
  return () => { active = null; clearTimeout(timer); stopListening(); };
}

// 현재 목표를 지원하는 호스트는 chatgpt-poc 하나다. 읽기 전용 세션에는 구독하지 않는다.
export function useObserveGoals(sessions: RefObject<Map<string, DesktopSession>>, enabled: boolean, visible: boolean) {
  const store = remoteHostStore(CHATGPT_POC_HOST);
  const connected = store(state => state.connection?.phase === "connected");
  const endpoint = store(state => state.connection?.endpoint);
  const thread = store(state => visible ? state.openThreadId : null);
  const foreground = useRef(visible);
  foreground.current = visible;
  useLayoutEffect(() => {
    useGoalFeed.setState(initial);
    return () => { active = null; useGoalFeed.setState(initial); };
  }, [enabled, endpoint]);
  useEffect(() => {
    if (!enabled) return;
    const session = sessions.current.get(CHATGPT_POC_HOST);
    if (!connected || !session) {
      useGoalFeed.setState({ busy: false, offline: "연결 끊김" });
      return;
    }
    return observeGoals(session, () => foreground.current);
  }, [enabled, connected, endpoint, sessions]);
  useEffect(() => { if (visible) active?.refresh(); }, [thread, visible]);
}

const attentionStorageKey = "akra.goal-attention";
const attentionFallback = new Set<string>();
function noticesFor(goals: Goal[]) {
  try {
    const values: unknown = JSON.parse(localStorage.getItem(attentionStorageKey) ?? "[]");
    const seen = new Set(Array.isArray(values) ? values.filter(value => typeof value === "string") : []);
    const notices = attentionNotices(goals, seen);
    if (notices.length) localStorage.setItem(attentionStorageKey, JSON.stringify([...seen].slice(-400)));
    return notices;
  } catch {
    return attentionNotices(goals, attentionFallback);
  }
}
