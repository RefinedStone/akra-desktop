// 저장한 view 의 패널이다 (plan 36 AU11, #3174). 대화의 view 카드와 같은 부품으로 그린다. 답 버튼은 쓰지 못한다: 답은
// 그 view 를 그린 대화의 모델 턴에만 뜻이 있다. 열기 버튼은 그 view 를 그린 스레드를 열었을 때만 쓴다: `akra:` 참조는
// 열린 스레드와 그 저장소에 묶이므로, 다른 대화에서 누르면 다른 저장소의 같은 경로를 연다.
import { ViewBody } from "../conversation/AgentViewCard";
import type { AgentView } from "../../shared/agentView";
import { useDesktopStore } from "../session/desktopStore";
import { useState } from "react";

import { toast } from "../session/uiStore";
import { removeSavedView, restoreSavedView, type SavedView, savedViewKey, useSavedViews } from "./savedViews";

const hasAction = (view: AgentView, type: "reply" | "open") =>
  view.parts.some((part) => part.type === "actions" && part.items.some((action) => action.type === type));

export default function SavedViewsPanel() {
  const saved = useSavedViews();
  const openThreadId = useDesktopStore((state) => state.openThreadId);
  const [removeFailed, setRemoveFailed] = useState(false);
  const remove = (entry: SavedView, index: number) => {
    const removed = removeSavedView(entry);
    setRemoveFailed(!removed);
    if (removed) toast("저장한 보기를 지웠습니다.", () => { if (!restoreSavedView(entry, index)) toast("저장한 보기를 되돌리지 못했습니다."); });
  };
  return (
    <section className="work-section" data-testid="saved-views-panel">
      <strong>저장한 보기</strong>
      {removeFailed && <p role="alert">지우지 못했습니다.</p>}
      {saved.length === 0 && <p className="muted">대화에서 에이전트가 보인 카드의 "패널에 저장"을 누르면 여기에 남습니다.</p>}
      {saved.map((entry, index) => (
        <article key={savedViewKey(entry)} className="agent-view" data-testid="saved-view" data-view-id={entry.id}>
          <ViewBody view={entry.view} canOpen={entry.sourceHost === null && entry.threadId === openThreadId} />
          <p className="muted">
            {new Date(entry.savedAt).toLocaleString()} 저장
            {hasAction(entry.view, "reply") && " · 답 버튼은 대화에서만 씁니다."}
            {entry.sourceHost === undefined && " · 출처를 확인할 수 없습니다. 링크를 쓰려면 원래 대화에서 다시 저장하세요."}
            {typeof entry.sourceHost === "string" && ` · 원격 호스트 ${entry.sourceHost} · 로컬 파일을 열 수 없습니다.`}
            {entry.sourceHost === null && hasAction(entry.view, "open") && entry.threadId !== openThreadId && " · 열기 버튼은 이 보기를 그린 대화를 열었을 때만 씁니다."}
            {" "}
            <button type="button" className="chip-button" onClick={() => remove(entry, index)} data-testid="saved-view-remove">삭제</button>
          </p>
        </article>
      ))}
    </section>
  );
}
