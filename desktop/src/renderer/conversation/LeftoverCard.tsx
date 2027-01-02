// Codex 가 이 대화에 남겨 둔 일이다. 말을 걸면 Codex 가 이것부터 스스로 시작하므로, 그 전에 사람이 정한다.
import { useState } from "react";

import { t } from "../../shared/i18n";
import { useDesktopStore } from "../session/desktopStore";
import { toast } from "../session/uiStore";
import { rememberPrompt } from "./promptHistory";

export interface LeftoverActions {
  clearQueued(ids: readonly string[]): Promise<void>;
  pauseGoal(): Promise<void>;
  start(): Promise<void>;
}

export function LeftoverCard({ actions }: { actions: LeftoverActions }) {
  const leftover = useDesktopStore((state) => state.leftover);
  const [busy, setBusy] = useState(false);
  if (!leftover) return null;
  const { queued, goal } = leftover;
  const run = (work: Promise<void>) => {
    setBusy(true);
    void work.catch((error: unknown) => toast(error instanceof Error ? error.message : String(error))).finally(() => setBusy(false));
  };
  const clear = async () => {
    // Codex 의 예약에 되돌려 넣으면 그 사이에 연결된 대화가 바로 시작한다. 그래서 글만 다시 부를 수 있게 한다. 기록은 50개까지이므로 하나로 남긴다.
    const kept = rememberPrompt(queued.map(({ text }) => text).join("\n\n"));
    await actions.clearQueued(queued.map(({ id }) => id));
    toast(t(kept ? "conversation.leftoverCleared" : "conversation.leftoverClearedOnly", { count: queued.length }));
  };
  return (
    <section className="queued-inputs" aria-label={t("conversation.leftover")} data-testid="leftover-card">
      <strong>{t("conversation.leftover")}</strong> <span className="muted">{t("conversation.leftoverHint")}</span>
      <ol>
        {queued.map(({ id, text }) => <li key={id}><span className="badge">{t("conversation.leftoverQueued")}</span><span className="queued-input-text" title={text}>{text || t("conversation.leftoverNoText")}</span></li>)}
        {goal !== null && <li><span className="badge">{t("conversation.leftoverGoal")}</span><span className="queued-input-text" title={goal}>{goal}</span></li>}
      </ol>
      <div className="leftover-actions">
        {queued.length > 0 && <button type="button" className="button" disabled={busy} onClick={() => run(clear())}>{t("conversation.leftoverClear", { count: queued.length })}</button>}
        {goal !== null && <button type="button" className="button" disabled={busy} onClick={() => run(actions.pauseGoal())}>{t("conversation.leftoverPause")}</button>}
        <button type="button" className="button" disabled={busy} onClick={() => run(actions.start())}>{t("conversation.leftoverStart")}</button>
      </div>
    </section>
  );
}
