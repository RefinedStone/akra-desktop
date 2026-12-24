// 입력창 위의 AI 화면 조작 줄이다 (plan 36 §5.8, §5.9): 이 대화에서 끄기와 모델이 가리킨 위치(스레드, 편집 중에 막은 패널)의 열기 칩.
// 대화별 켜짐은 main 이 가진다. 같은 대화를 보이는 모든 창이 같은 값을 본다.
import { useEffect, useState, useSyncExternalStore } from "react";
import type { AgentUiBridge, AgentUiThreadState } from "../../shared/agentUi";
import type { AkraReference } from "../../shared/akraReference";
import { openAkraReference } from "../session/akraReferences";
import { useDesktopStore } from "../session/desktopStore";
import { useSettings } from "../session/settingsStore";
import { hasUnsavedEdits } from "../session/unsavedEdits";
import { useAgentUi } from "./agentUiHost";
import { invalidateScreenWatch, runningTurnId, screenWatchEpoch, subscribeScreenWatchEpoch, watchScreen } from "./screenEvents";
import { discardingUnsaved, useUiStore } from "../session/uiStore";

/** 칩에 보일 목적지이다. 사람이 어디로 가는지 알고 누른다. */
export function describeReference(reference: AkraReference): string {
  switch (reference.kind) {
    case "panel": return `패널 ${reference.id}`;
    case "review": return `변경 파일 ${reference.path}${reference.line === undefined ? "" : `:${reference.line}`}`;
    case "commit": return `커밋 ${reference.sha.slice(0, 12)}`;
    case "task": return `작업 ${reference.id}`;
    case "thread": return `대화 ${reference.id.slice(0, 8)}`;
  }
}

function useThreadState(bridge: AgentUiBridge, threadId: string | null): AgentUiThreadState | null {
  const [state, setState] = useState<AgentUiThreadState | null>(null);
  useEffect(() => {
    setState(null);
    if (!threadId) return;
    let current = true;
    let observed = false;
    const unsubscribe = bridge.onState((next) => {
      if (!current || next.threadId !== threadId) return;
      observed = true;
      if ((!next.registered || !next.enabled) && useDesktopStore.getState().openThreadId === threadId) invalidateScreenWatch();
      setState(next);
    });
    // An older state() response must not overwrite a newer notification.
    void bridge.state(threadId).then((next) => { if (current && !observed) setState(next); }, () => undefined);
    return () => { current = false; unsubscribe(); };
  }, [bridge, threadId]);
  return state;
}

export function AgentUiBar({ bridge, threadId, onOpenThread, onReconnect }: {
  bridge: AgentUiBridge; threadId: string | null; onOpenThread(threadId: string): void; onReconnect(): void;
}) {
  const setting = useSettings((state) => state.agentUi);
  const thread = useThreadState(bridge, threadId);
  const pointer = useAgentUi((state) => state.pointer);
  const pointed = pointer !== null && pointer.fromThread === threadId ? pointer.reference : null;
  // 저장하지 않은 편집이 열려 있으면 한 번 더 묻는다. 칩을 누르는 것만으로 편집을 버리지 않는다.
  const [confirming, setConfirming] = useState(false);
  useEffect(() => setConfirming(false), [pointer]);
  const openPointed = (reference: AkraReference) => {
    useAgentUi.setState({ pointer: null });
    if (reference.kind === "thread") onOpenThread(reference.id);
    else if (confirming) discardingUnsaved(() => openAkraReference(reference));
    else openAkraReference(reference);
  };
  const requestOpen = (reference: AkraReference) => {
    if (hasUnsavedEdits() && !confirming) setConfirming(true);
    else openPointed(reference);
  };
  // 화면 사건은 이 대화의 턴이 도는 동안만 모은다 (plan 36 §5.6). 턴이 끝나거나 끄면 모은 사건을 버린다.
  const turnId = useDesktopStore(runningTurnId);
  const view = useUiStore((state) => state.view);
  const epoch = useSyncExternalStore(subscribeScreenWatchEpoch, screenWatchEpoch);
  const watching = !!threadId && view === "thread" && setting && thread?.threadId === threadId && thread.enabled && turnId !== null;
  useEffect(() => { if (threadId && turnId) bridge.turn(threadId, turnId); }, [bridge, threadId, turnId]);
  useEffect(() => watching && screenWatchEpoch() === epoch ? watchScreen() : undefined, [watching, threadId, turnId, epoch]);
  const canToggle = thread?.registered || thread?.optedOut;
  if (!threadId || !setting || (!canToggle && pointed === null)) return null;
  return (
    <div className="agent-ui-bar" data-testid="agent-ui-bar">
      {watching && <span className="agent-ui-opened" data-testid="agent-ui-watching">AI 가 이 창을 보는 중</span>}
      {thread && canToggle && (
        <button type="button" className="agent-ui-toggle" aria-pressed={thread.enabled} data-testid="agent-ui-toggle"
          onClick={() => void bridge.setEnabled(threadId, !thread.enabled).then(() => {
            // OFF 상태로 연 창은 기존 등록이 있어도 자기 claim이 없다. 명시적 ON에서 재개해 확보한다.
            if (!thread.enabled && useSettings.getState().agentUi &&
                useDesktopStore.getState().openThreadId === threadId && useUiStore.getState().view === "thread") onReconnect();
          }).catch(() => undefined)}>
          {thread.enabled ? "AI 화면 조작 켜짐 · 이 대화에서 끄기" : "AI 화면 조작 꺼짐 · 켜기"}
        </button>
      )}
      {pointed !== null && (
        <span className="agent-ui-pointer" data-testid="agent-ui-pointer">
          {pointer?.held && <span>{pointer.held === "dialog" ? "대화 상자가 열려 있어 열지 않음" : "편집 중이라 열지 않음"}</span>}
          {confirming ? (
            <>
              <span data-testid="agent-ui-pointer-confirm">저장하지 않은 편집이 사라질 수 있습니다.</span>
              <button type="button" onClick={() => openPointed(pointed)}>그래도 열기</button>
              <button type="button" onClick={() => setConfirming(false)}>취소</button>
            </>
          ) : (
            <button type="button" onClick={() => requestOpen(pointed)}>{`AI 가 가리킴 · ${describeReference(pointed)} 열기`}</button>
          )}
          <button type="button" className="icon-button" aria-label="가리킴 닫기" onClick={() => useAgentUi.setState({ pointer: null })}>×</button>
        </span>
      )}
    </div>
  );
}
