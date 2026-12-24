// 패널 안에만 있는 저장하지 않은 편집이다 (plan 36 §4.2). AI 가 패널을 바꾸면 그 편집이 사라지므로, 편집 화면이
// 열려 있는 동안 AI 의 패널 열기는 사람에게 넘긴다. 사람이 누른 버튼은 막지 않고, 버릴 글이 있으면 먼저 묻는다.
import { useEffect } from "react";

const holders = new Map<symbol, string | null>();
const watchers = new Set<(unsaved: boolean) => void>();
const changed = () => { for (const watcher of watchers) watcher(unsavedQuestion() !== null); };

/** 버릴 글이 있는지 바뀔 때마다 알린다. 창을 닫기 전에 묻는 main 이 쓴다. */
export function watchUnsaved(watcher: (unsaved: boolean) => void): () => void {
  watchers.add(watcher);
  return () => { watchers.delete(watcher); };
}

/**
 * AI 의 패널 전환을 막는다. 돌려받은 함수로 푼다. 글 자체는 받지 않는다(민감 입력 경로).
 * `question` 은 사람이 패널을 바꾸거나 닫을 때 물을 말이다. 버릴 글이 있을 때만 준다. 묻는 곳은 `uiStore` 이다.
 */
export function holdUnsavedEdits(question: string | null = null): () => void {
  const holder = Symbol("unsaved-edits");
  holders.set(holder, question);
  changed();
  return () => { holders.delete(holder); changed(); };
}

/** 이 컴포넌트가 붙어 있는 동안 AI 의 패널 전환을 막는다. */
export function useUnsavedEditsHold(question: string | null = null): void {
  useEffect(() => holdUnsavedEdits(question), [question]);
}

export function unsavedQuestion(): string | null {
  return [...holders.values()].find((question) => question !== null) ?? null;
}

export function hasUnsavedEdits(): boolean {
  return holders.size > 0;
}
