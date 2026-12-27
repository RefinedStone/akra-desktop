// 문맥 사용량과 수동 압축이다 (plan 47). 막대의 고리를 누르면 압축 단추가 나오고, 압축의 상태는 입력창 위에 남는다.
import { type ReactNode, useState, useSyncExternalStore } from "react";
import { Icon } from "../design/icons";
import { PopButton } from "../design/PopButton";
import { useDesktopStore } from "../session/desktopStore";
import type { ThreadCompactionController } from "../session/threadCompaction";
import "./threadCompaction.css";

interface CompactionProps { controller: ThreadCompactionController; threadId: string }

function CompactionMenu({ controller, threadId, close }: CompactionProps & { close(): void }) {
  // 선택, 접속, 읽기 잠금, 턴 변화를 따라 버튼의 가용성을 다시 계산한다.
  useDesktopStore(state => state.connection);
  useDesktopStore(state => state.writerElsewhere);
  useDesktopStore(state => state.transcript);
  useSyncExternalStore(controller.subscribe, () => controller.snapshot(threadId));
  const [failure, setFailure] = useState<string | null>(null);
  const unavailable = controller.unavailableReason(threadId);
  const submit = () => {
    void controller.prepare().then(() => { controller.start(threadId); close(); })
      .catch((error: unknown) => setFailure(error instanceof Error ? error.message : "압축을 시작하지 못했습니다."));
  };
  return <>
    <p>{unavailable ?? "엔진이 앞 대화를 줄입니다. 모델 사용량이 발생할 수 있습니다."}</p>
    {failure && <p className="error" role="alert">{failure}</p>}
    <div className="pop-actions"><button type="button" className="button" data-testid="compact-start" disabled={unavailable !== null} onClick={submit}>문맥 압축</button></div>
  </>;
}

/** `ring` 은 사용량 고리이다. 사용량을 모르면 null 이고 글자만 보인다. */
export function ContextButton({ controller, threadId, percent, ring }: CompactionProps & { percent: number | null; ring: ReactNode }) {
  const title = percent === null ? "문맥 압축" : `문맥 ${percent}% 사용, 압축`;
  return <PopButton testId="thread-compaction" title={title} label={ring ?? "문맥"}>
    {(close) => <>
      <h4>{percent === null ? "문맥 사용량을 아직 모릅니다" : `문맥 ${percent}% 사용`}</h4>
      <CompactionMenu controller={controller} threadId={threadId} close={close} />
    </>}
  </PopButton>;
}

/** 진행 중, 완료, 실패를 창이 닫혀 있어도 보인다. 끝난 결과는 닫을 수 있다. */
export function CompactionStatus({ controller, threadId }: CompactionProps) {
  const state = useSyncExternalStore(controller.subscribe, () => controller.snapshot(threadId));
  const [failure, setFailure] = useState<string | null>(null);
  const [dismissed, setDismissed] = useState<typeof state | null>(null);
  if (!state.message || dismissed === state) return null;
  const settled = state.phase === "completed" || state.phase === "failed" || state.phase === "unsupported";
  const refresh = () => {
    setFailure(null);
    void controller.refresh(threadId).catch(error => setFailure(error instanceof Error ? error.message : "압축 결과를 확인하지 못했습니다."));
  };
  return <div className="thread-compaction">
    <p role={failure || state.phase === "failed" ? "alert" : "status"} data-testid="compact-status" data-phase={state.phase}>{failure ?? state.message}</p>
    {state.phase === "unknown" && <button type="button" className="chip-button" data-testid="compact-refresh" disabled={state.checking} onClick={refresh}>{state.checking ? "확인 중…" : "상태 다시 확인"}</button>}
    {settled && <button type="button" className="icon-button" title="압축 결과 닫기" aria-label="압축 결과 닫기" onClick={() => setDismissed(state)}><Icon name="close" size={12} /></button>}
  </div>;
}
