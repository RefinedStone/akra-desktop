// 저장한 view 의 패널이다 (plan 36 AU11, #3174). 대화의 view 카드와 같은 부품으로 그린다. 답 버튼은 쓰지 못한다: 답은
// 그 view 를 그린 대화의 모델 턴에만 뜻이 있다. 열기 버튼은 그 view 를 그린 스레드를 열었을 때만 쓴다: `akra:` 참조는
// 열린 스레드와 그 저장소에 묶이므로, 다른 대화에서 누르면 다른 저장소의 같은 경로를 연다.
import { ViewBody } from "../conversation/AgentViewCard";
import type { AgentView } from "../../shared/agentView";
import { locale, t } from "../../shared/i18n";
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
  const remove = (entry: SavedView) => {
    const removed = removeSavedView(entry);
    setRemoveFailed(!removed);
    if (removed) toast(t("savedViews.removed"), () => { if (!restoreSavedView(entry)) toast(t("savedViews.restoreFailed")); });
  };
  return (
    <section className="work-section" data-testid="saved-views-panel">
      <strong>{t("savedViews.title")}</strong>
      {removeFailed && <p role="alert">{t("savedViews.removeFailed")}</p>}
      {saved.length === 0 && <p className="muted">{t("savedViews.empty")}</p>}
      {saved.map((entry) => (
        <article key={savedViewKey(entry)} className="agent-view" data-testid="saved-view" data-view-id={entry.id}>
          <ViewBody view={entry.view} canOpen={entry.sourceHost === null && entry.threadId === openThreadId} />
          <p className="muted">
            {t("savedViews.savedAt", { time: new Date(entry.savedAt).toLocaleString(locale()) })}
            {hasAction(entry.view, "reply") && ` · ${t("savedViews.replyOnlyInThread")}`}
            {entry.sourceHost === undefined && ` · ${t("savedViews.sourceUnknown")}`}
            {typeof entry.sourceHost === "string" && ` · ${t("savedViews.remoteSource", { host: entry.sourceHost })}`}
            {entry.sourceHost === null && hasAction(entry.view, "open") && entry.threadId !== openThreadId && ` · ${t("savedViews.openInSourceThread")}`}
            {" "}
            <button type="button" className="chip-button" onClick={() => remove(entry)} data-testid="saved-view-remove">{t("common.delete")}</button>
          </p>
        </article>
      ))}
    </section>
  );
}
