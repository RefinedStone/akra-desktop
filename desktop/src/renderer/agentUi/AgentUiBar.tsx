// 입력창 위의 AI 화면 조작 줄이다 (plan 36 §5.8, §5.9): 이 대화에서 끄기와 모델이 가리킨 스레드의 열기 칩.
import { useSettings } from "../session/settingsStore";
import { setAgentUiEnabled, useAgentUi } from "./agentUiHost";

export function AgentUiBar({ threadId, onOpenThread }: { threadId: string | null; onOpenThread(threadId: string): void }) {
  const setting = useSettings((state) => state.agentUi);
  const enabled = useAgentUi((state) => threadId === null ? undefined : state.threads[threadId]);
  const pointer = useAgentUi((state) => state.pointer);
  const pointed = pointer !== null && pointer.fromThread === threadId ? pointer.threadId : null;
  if (!threadId || !setting || (enabled === undefined && pointed === null)) return null;
  return (
    <div className="agent-ui-bar" data-testid="agent-ui-bar">
      {enabled !== undefined && (
        <button type="button" className="agent-ui-toggle" aria-pressed={enabled} onClick={() => setAgentUiEnabled(threadId, !enabled)} data-testid="agent-ui-toggle">
          {enabled ? "AI 화면 조작 켜짐 · 이 대화에서 끄기" : "AI 화면 조작 꺼짐 · 켜기"}
        </button>
      )}
      {pointed !== null && (
        <span className="agent-ui-pointer" data-testid="agent-ui-pointer">
          <button type="button" onClick={() => { useAgentUi.setState({ pointer: null }); onOpenThread(pointed); }}>AI 가 가리킴 · 열기</button>
          <button type="button" className="icon-button" aria-label="가리킴 닫기" onClick={() => useAgentUi.setState({ pointer: null })}>×</button>
        </span>
      )}
    </div>
  );
}
