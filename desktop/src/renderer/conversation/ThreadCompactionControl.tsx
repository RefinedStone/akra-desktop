// 문맥 사용량과 수동 압축이다 (plan 47). 막대의 고리를 누르면 압축 단추가 나오고, 압축의 상태는 입력창 위에 남는다.
import { type ReactNode, useState, useSyncExternalStore } from "react";
import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { PopButton } from "../design/PopButton";
import { useDesktopStore } from "../session/desktopStore";
import type { ThreadCompactionController } from "../session/threadCompaction";
import { useAction } from "../work/useAction";
import "./threadCompaction.css";

interface CompactionProps { controller: ThreadCompactionController; threadId: string }

function CompactionMenu({ controller, threadId, close }: CompactionProps & { close(): void }) {
  // 선택, 접속, 읽기 잠금, 턴 변화를 따라 버튼의 가용성을 다시 계산한다.
  useDesktopStore(state => state.connection);
  useDesktopStore(state => state.writerElsewhere);
  useDesktopStore(state => state.transcript);
  useSyncExternalStore(controller.subscribe, () => controller.snapshot(threadId));
  const { busy, error: failure, run } = useAction();
  const unavailable = controller.unavailableReason(threadId);
  // 보기만 하던 큰 대화는 연결하는 데 몇 초가 걸린다.
  const submit = () => void run(async () => { await controller.prepare(); controller.start(threadId); close(); });
  return <>
    <p>{unavailable ?? t("conversation.compactHint")}</p>
    {failure && <p className="error" role="alert">{failure}</p>}
    <div className="pop-actions"><button type="button" className="button" data-testid="compact-start" disabled={busy || unavailable !== null} onClick={submit}>{busy ? t("conversation.compactConnecting") : t("conversation.compact")}</button></div>
  </>;
}

/** `ring` 은 사용량 고리이다. 사용량을 모르면 null 이고 글자만 보인다. */
export function ContextButton({ controller, threadId, percent, ring }: CompactionProps & { percent: number | null; ring: ReactNode }) {
  const title = percent === null ? t("conversation.compact") : t("conversation.contextCompact", { percent });
  return <PopButton testId="thread-compaction" title={title} label={ring ?? t("conversation.context")}>
    {(close) => <>
      <h4>{percent === null ? t("conversation.contextUnknown") : t("conversation.contextPercent", { percent })}</h4>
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
    void controller.refresh(threadId).catch(error => setFailure(error instanceof Error ? error.message : t("conversation.compactUnknown")));
  };
  return <div className="thread-compaction">
    <p role={failure || state.phase === "failed" ? "alert" : "status"} data-testid="compact-status" data-phase={state.phase}>{failure ?? state.message}</p>
    {state.phase === "unknown" && <button type="button" className="chip-button" data-testid="compact-refresh" disabled={state.checking} onClick={refresh}>{state.checking ? t("common.checking") : t("conversation.checkState")}</button>}
    {settled && <button type="button" className="icon-button" title={t("conversation.closeCompact")} aria-label={t("conversation.closeCompact")} onClick={() => setDismissed(state)}><Icon name="close" size={12} /></button>}
  </div>;
}
