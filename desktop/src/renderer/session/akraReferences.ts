// `akra:` 참조의 위치를 연다 (plan 36 §5.8). 답변의 버튼과 AI 화면 조작의 `ui_open` 이 함께 쓴다.
import { useEffect, useState } from "react";
import type { AkraReference } from "../../shared/akraReference";
import type { ViewingLocation } from "../conversation/viewingLabel";
import { isPanelId, type PanelId } from "../extensions/panelDefinitions";
import { useDesktopStore } from "./desktopStore";
import { openingPanel, openPanel, type ReviewFolder, useUiStore } from "./uiStore";

type Located = Extract<AkraReference, { kind: "review" | "commit" | "task" }>;
const PANEL_OF: Record<Located["kind"], PanelId> = { review: "review", commit: "graph", task: "kernel" };
const PENDING_EVENT = "akra:reference-pending";
/** 패널이 이 시간 안에 가져가지 않은 위치는 버린다. 나중에 그 패널을 열 때 엉뚱한 곳으로 옮기지 않는다. */
const PENDING_MS = 10_000;
/** 누가 위치를 열었는가이다. `agent` 는 대화 안의 모델(`ui_open`)이고, 그 밖은 사람이 누른 것이다. */
export type ReferenceOrigin = "user" | "agent";
/** 위치는 만든 대화(그 저장소)에서만 쓴다. 다른 대화의 패널이 가져가면 다른 저장소의 커밋·파일을 연다. */
let pending: { reference: Located; at: number; threadId: string | null; origin: ReferenceOrigin } | null = null;
/**
 * 모델이 연 위치를 패널이 막 가져갔다. 패널은 그 위치를 고른 뒤 effect 에서 화면 위치를 알린다. 그 다음 위치 알림이
 * 이 위치와 같으면 모델의 선택이다 (plan 36 §5.6). 가져가기 전의 사용자 선택에는 이 표시가 없다.
 */
let agentApplied: { panel: PanelId; reference: Located } | null = null;

useDesktopStore.subscribe((state, previous) => {
  if (state.openThreadId !== previous.openThreadId) {
    pending = null;
    agentApplied = null;
  }
});

/** 참조가 여는 옆 패널이다. 스레드와 모르는 패널은 null 이다. */
export function referencePanel(reference: AkraReference): PanelId | null {
  if (reference.kind === "thread") return null;
  if (reference.kind === "panel") return isPanelId(reference.id) ? reference.id : null;
  return PANEL_OF[reference.kind];
}

/**
 * 옆 패널과 패널 안의 위치를 연다. 패널 안의 위치는 패널이 준비되면 가져간다. 스레드는 열지 않는다: 본문 보기는
 * 사람이 바꾼다. 열지 못하면 false 이다. 변경 파일의 경로는 대화의 작업 폴더에서 시작한다. 다른 저장소의 파일이면 `reviewFolder` 를 준다.
 */
export function openAkraReference(reference: AkraReference, origin: ReferenceOrigin = "user", reviewFolder: ReviewFolder | null = null): boolean {
  switch (reference.kind) {
    case "thread":
      return false;
    case "panel":
      if (!isPanelId(reference.id)) return false;
      openPanel(reference.id);
      return true;
    default: {
      const { openThreadId: threadId } = useDesktopStore.getState();
      openingPanel(PANEL_OF[reference.kind], () => {
        pending = { reference, at: Date.now(), threadId, origin };
        if (reference.kind === "review") useUiStore.setState({ reviewFolder });
        openPanel(PANEL_OF[reference.kind]);
        window.dispatchEvent(new Event(PENDING_EVENT));
      });
      return true;
    }
  }
}

/** 기다리는 위치가 `kind` 이면 한 번 준다. 오래된 위치는 버린다. */
export function takePendingReference<K extends Located["kind"]>(kind: K, now = Date.now()): Extract<Located, { kind: K }> | null {
  if (pending?.reference.kind !== kind) return null;
  const { reference, at, threadId, origin } = pending;
  pending = null;
  const sameThread = threadId === useDesktopStore.getState().openThreadId;
  if (!sameThread || now - at > PENDING_MS) return null;
  // 가져간 패널이 곧 이 위치를 고른다. 사람이 연 위치는 표시하지 않고, 지난 표시도 지운다.
  agentApplied = origin === "agent" ? { panel: PANEL_OF[kind], reference } : null;
  return reference as Extract<Located, { kind: K }>;
}

/**
 * 패널이 알린 위치가 모델이 연 위치인가이다. 표시는 그 패널의 다음 위치 알림 한 번에 쓰고 지운다. 다른 위치(그사이
 * 사용자가 고른 것)이면 false 이다.
 */
export function takeAgentSelection(panel: PanelId, location: ViewingLocation | undefined): boolean {
  if (agentApplied?.panel !== panel) return false;
  const { reference } = agentApplied;
  agentApplied = null;
  return reference.kind === "commit" && location?.kind === "commit" && location.commit.startsWith(reference.sha);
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
