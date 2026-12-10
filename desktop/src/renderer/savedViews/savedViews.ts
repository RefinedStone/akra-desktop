// 사람이 패널에 저장한 view 이다 (plan 36 AU11, #3174). 대화의 `ui_present` view 를 그대로 둔다: 선언형 JSON 이고 코드를
// 실행하지 않는다. 이 컴퓨터의 localStorage 에만 둔다. 읽을 때 대화와 같은 검사(`parseAgentView`)를 다시 한다.
import { useSyncExternalStore } from "react";

import { type AgentView, parseAgentView } from "../../shared/agentView";

export interface SavedView {
  readonly id: string;
  /** view 를 그린 스레드이다. 열기 버튼은 이 스레드를 열었을 때만 쓴다: `akra:` 참조는 열린 스레드에 묶인다. */
  readonly threadId: string;
  readonly view: AgentView;
  readonly savedAt: string;
}

export const SAVED_VIEWS_KEY = "akra.savedViews";
export const SAVED_VIEW_LIMIT = 50;

/** 읽을 수 있는 항목만 준다. 틀린 항목은 버린다. */
export function parseSavedViews(raw: string | null): SavedView[] {
  try {
    const stored: unknown = JSON.parse(raw ?? "[]");
    if (!Array.isArray(stored)) return [];
    return stored.flatMap((entry: unknown) => {
      const { id, threadId, view, savedAt } = (entry ?? {}) as { id?: unknown; threadId?: unknown; view?: unknown; savedAt?: unknown };
      const parsed = parseAgentView(view);
      return typeof id === "string" && typeof threadId === "string" && typeof savedAt === "string" && parsed ? [{ id, threadId, view: parsed, savedAt }] : [];
    }).slice(0, SAVED_VIEW_LIMIT);
  } catch {
    return [];
  }
}

/** 새 항목을 맨 앞에 둔다. 같은 view 를 다시 저장하면 앞의 항목을 바꾼다. */
export function withSavedView(list: readonly SavedView[], entry: SavedView): SavedView[] {
  return [entry, ...list.filter((saved) => saved.id !== entry.id)].slice(0, SAVED_VIEW_LIMIT);
}

export function withoutSavedView(list: readonly SavedView[], id: string): SavedView[] {
  return list.filter((saved) => saved.id !== id);
}

const listeners = new Set<() => void>();
let cache: { raw: string | null; list: SavedView[] } | null = null;

function snapshot(): SavedView[] {
  let raw: string | null = null;
  try { raw = window.localStorage.getItem(SAVED_VIEWS_KEY); } catch { /* 읽지 못하면 빈 목록이다. */ }
  if (!cache || cache.raw !== raw) cache = { raw, list: parseSavedViews(raw) };
  return cache.list;
}

// 쓰기는 읽고 고쳐 쓰기이고 창 사이에서 묶이지 않는다. 쓰기는 사람의 누름 하나마다 한 번이고 그때 목록을 새로 읽으므로,
// 두 창에서 같은 순간에 누를 때만 한쪽이 지워진다. 그 경우는 받아들인다 (#3383 리뷰).
function write(list: readonly SavedView[]): boolean {
  try {
    window.localStorage.setItem(SAVED_VIEWS_KEY, JSON.stringify(list));
  } catch {
    return false;
  }
  for (const listener of listeners) listener();
  return true;
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  // 다른 창이 저장하거나 지운 것도 받는다.
  window.addEventListener("storage", listener);
  return () => { listeners.delete(listener); window.removeEventListener("storage", listener); };
}

export function useSavedViews(): SavedView[] {
  return useSyncExternalStore(subscribe, snapshot, snapshot);
}

/** 사람의 누름으로만 부른다. 저장하지 못하면 false 이다. */
export function saveView(id: string, threadId: string, view: AgentView): boolean {
  return write(withSavedView(snapshot(), { id, threadId, view, savedAt: new Date().toISOString() }));
}

export function removeSavedView(id: string): boolean {
  return write(withoutSavedView(snapshot(), id));
}
