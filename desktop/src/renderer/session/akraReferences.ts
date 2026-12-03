// `akra:` 참조의 위치를 연다 (plan 36 §5.8). 답변의 버튼과 AI 화면 조작의 `ui_open` 이 함께 쓴다.
import { useEffect, useState } from "react";
import type { AkraReference } from "../../shared/akraReference";
import { isPanelId, type PanelId } from "../extensions/panelDefinitions";
import { useDesktopStore } from "./desktopStore";
import { openPanel } from "./uiStore";

type Located = Extract<AkraReference, { kind: "review" | "commit" | "task" }>;
const PANEL_OF: Record<Located["kind"], PanelId> = { review: "review", commit: "graph", task: "kernel" };
const PENDING_EVENT = "akra:reference-pending";
/** 패널이 이 시간 안에 가져가지 않은 위치는 버린다. 나중에 그 패널을 열 때 엉뚱한 곳으로 옮기지 않는다. */
const PENDING_MS = 10_000;
/** 위치는 만든 대화(그 저장소)에서만 쓴다. 다른 대화의 패널이 가져가면 다른 저장소의 커밋·파일을 연다. */
let pending: { reference: Located; at: number; threadId: string | null } | null = null;

useDesktopStore.subscribe((state, previous) => {
  if (state.openThreadId !== previous.openThreadId) pending = null;
});

/** 참조가 여는 옆 패널이다. 스레드와 모르는 패널은 null 이다. */
export function referencePanel(reference: AkraReference): PanelId | null {
  if (reference.kind === "thread") return null;
  if (reference.kind === "panel") return isPanelId(reference.id) ? reference.id : null;
  return PANEL_OF[reference.kind];
}

/**
 * 옆 패널과 패널 안의 위치를 연다. 패널 안의 위치는 패널이 준비되면 가져간다. 스레드는 열지 않는다: 본문 보기는
 * 사람이 바꾼다. 열지 못하면 false 이다.
 */
export function openAkraReference(reference: AkraReference): boolean {
  switch (reference.kind) {
    case "thread":
      return false;
    case "panel":
      if (!isPanelId(reference.id)) return false;
      openPanel(reference.id);
      return true;
    default:
      pending = { reference, at: Date.now(), threadId: useDesktopStore.getState().openThreadId };
      openPanel(PANEL_OF[reference.kind]);
      window.dispatchEvent(new Event(PENDING_EVENT));
      return true;
  }
}

/** 기다리는 위치가 `kind` 이면 한 번 준다. 오래된 위치는 버린다. */
export function takePendingReference<K extends Located["kind"]>(kind: K, now = Date.now()): Extract<Located, { kind: K }> | null {
  if (pending?.reference.kind !== kind) return null;
  const { reference, at, threadId } = pending;
  pending = null;
  const sameThread = threadId === useDesktopStore.getState().openThreadId;
  return sameThread && now - at <= PENDING_MS ? reference as Extract<Located, { kind: K }> : null;
}

/** 패널이 준비되면(`ready`) 기다리는 위치를 가져가 `apply` 한다. 패널이 열려 있을 때 온 위치도 받는다. */
export function usePendingReference<K extends Located["kind"]>(kind: K, ready: boolean, apply: (reference: Extract<Located, { kind: K }>) => void): void {
  const [signal, setSignal] = useState(0);
  useEffect(() => {
    const bump = () => setSignal(value => value + 1);
    window.addEventListener(PENDING_EVENT, bump);
    return () => window.removeEventListener(PENDING_EVENT, bump);
  }, []);
  useEffect(() => {
    if (!ready) return;
    const reference = takePendingReference(kind);
    if (reference) apply(reference);
  }, [ready, signal]);
}
