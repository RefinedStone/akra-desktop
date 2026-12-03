// 입력창 위의 AI 화면 조작 줄이다 (plan 36 §5.8, §5.9): 이 대화에서 끄기와 모델이 가리킨 위치(스레드, 편집 중에 막은 패널)의 열기 칩.
// 대화별 켜짐은 main 이 가진다. 같은 대화를 보이는 모든 창이 같은 값을 본다.
import { useEffect, useState } from "react";
import type { AgentUiBridge, AgentUiThreadState } from "../../shared/agentUi";
import type { AkraReference } from "../../shared/akraReference";
import { openAkraReference } from "../session/akraReferences";
import { useSettings } from "../session/settingsStore";
import { useAgentUi } from "./agentUiHost";

function useThreadState(bridge: AgentUiBridge, threadId: string | null): AgentUiThreadState | null {
  const [state, setState] = useState<AgentUiThreadState | null>(null);
  useEffect(() => {
    setState(null);
    if (!threadId) return;
    let current = true;
    const unsubscribe = bridge.onState((next) => { if (next.threadId === threadId) setState(next); });
    void bridge.state(threadId).then((next) => { if (current) setState(next); }, () => undefined);
    return () => { current = false; unsubscribe(); };
  }, [bridge, threadId]);
  return state;
}

export function AgentUiBar({ bridge, threadId, onOpenThread }: { bridge: AgentUiBridge; threadId: string | null; onOpenThread(threadId: string): void }) {
  const setting = useSettings((state) => state.agentUi);
  const thread = useThreadState(bridge, threadId);
  const pointer = useAgentUi((state) => state.pointer);
  const pointed = pointer !== null && pointer.fromThread === threadId ? pointer.reference : null;
  // 사람이 누르면 연다. 스레드는 본문 보기를 바꾸고, 패널은 사람이 편집을 두고 가기로 정한 것이다.
  const openPointed = (reference: AkraReference) => {
    useAgentUi.setState({ pointer: null });
    if (reference.kind === "thread") onOpenThread(reference.id);
    else openAkraReference(reference);
  };
  if (!threadId || !setting || (!thread?.registered && pointed === null)) return null;
  return (
    <div className="agent-ui-bar" data-testid="agent-ui-bar">
      {thread?.registered && (
        <button type="button" className="agent-ui-toggle" aria-pressed={thread.enabled} data-testid="agent-ui-toggle"
          onClick={() => void bridge.setEnabled(threadId, !thread.enabled).catch(() => undefined)}>
          {thread.enabled ? "AI 화면 조작 켜짐 · 이 대화에서 끄기" : "AI 화면 조작 꺼짐 · 켜기"}
        </button>
      )}
      {pointed !== null && (
        <span className="agent-ui-pointer" data-testid="agent-ui-pointer">
          <button type="button" onClick={() => openPointed(pointed)}>AI 가 가리킴 · 열기</button>
          <button type="button" className="icon-button" aria-label="가리킴 닫기" onClick={() => useAgentUi.setState({ pointer: null })}>×</button>
        </span>
      )}
    </div>
  );
}
