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

type Binding = { session: DesktopSession; epoch: number; refresh(): void };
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
    if (binding === active) useGoalFeed.setState({ busy: false });
  }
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
    let timer: number | undefined;
    let reading = false;
    const binding: Binding = { session, epoch: 0, refresh };
    active = binding;
    async function refresh() {
      if (binding !== active || reading) return;
      window.clearTimeout(timer);
      const before = binding.epoch;
      reading = true;
      try {
        if (useGoalFeed.getState().busy) return;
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
        if (binding === active) timer = window.setTimeout(refresh, foreground.current ? 4_000 : 15_000);
      }
    }
    useGoalFeed.setState({ busy: false });
    void refresh();
    return () => { active = null; window.clearTimeout(timer); };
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
