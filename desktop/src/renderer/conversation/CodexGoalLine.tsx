// 열린 대화의 Codex 목표를 입력창 위에 한 줄로 알린다. 켜진 목표는 부탁하지 않은 턴의 까닭이므로, 여기서 멈추고 이어 간다.
import { useState } from "react";

import { locale, t } from "../../shared/i18n";
import type { ThreadGoal } from "../../shared/protocol/generated/v2/ThreadGoal";
import type { ThreadGoalStatus } from "../../shared/protocol/generated/v2/ThreadGoalStatus";
import { Icon } from "../design/icons";
import { PopButton } from "../design/PopButton";
import { useCodexGoal } from "../session/codexGoal";
import { useDesktopStore } from "../session/desktopStore";
import { toast } from "../session/uiStore";
import { formatDuration } from "./turnBlocks";

const STATES: Record<Exclude<ThreadGoalStatus, "complete">, string> = {
  active: t("conversation.codexGoalActive"),
  paused: t("conversation.codexGoalPaused"),
  blocked: t("conversation.codexGoalBlocked"),
  usageLimited: t("conversation.codexGoalUsageLimited"),
  budgetLimited: t("conversation.codexGoalBudgetLimited"),
};

interface CodexGoalActions {
  change(threadId: string, status: "active" | "paused" | null): Promise<void>;
  restore(goal: ThreadGoal): Promise<void>;
}

const fail = (error: unknown) => toast(error instanceof Error ? error.message : String(error));

export function CodexGoalLine({ change, restore }: CodexGoalActions) {
  const openThreadId = useDesktopStore((state) => state.openThreadId);
  const elsewhere = useDesktopStore((state) => state.writerElsewhere || state.lockedElsewhere);
  // 시작하지 않은 목표와 예약한 말은 "남은 일" 카드가 먼저 묻는다.
  const asked = useDesktopStore((state) => state.leftover !== null);
  const { threadId, goal } = useCodexGoal();
  const [busy, setBusy] = useState(false);
  if (!goal || !threadId || threadId !== openThreadId || goal.status === "complete" || elsewhere || asked) return null;
  const { status } = goal;
  const run = (next: "active" | "paused" | null) => {
    setBusy(true);
    void change(threadId, next)
      .then(() => { if (next === null) toast(t("conversation.codexGoalCleared"), () => void restore(goal).catch(fail)); }, fail)
      .finally(() => setBusy(false));
  };
  return (
    <div className="running-commands" data-testid="codex-goal">
      <PopButton testId="codex-goal-open" className="subtle-button" title={goal.objective}
        label={<><Icon name="target" size={13} /><span>{t("conversation.codexGoal", { state: STATES[status] })}</span><span className="codex-goal-text">{goal.objective}</span></>}>
        {() => <>
          <p className="codex-goal-objective">{goal.objective}</p>
          <p className="muted">{t("conversation.codexGoalUsed", { time: formatDuration(goal.timeUsedSeconds * 1000), tokens: goal.tokensUsed.toLocaleString(locale()) })}</p>
          <p className="muted">{status === "active" ? t("conversation.codexGoalActiveHint") : t("conversation.codexGoalStoppedHint")}</p>
          <div className="leftover-actions">
            {status === "active" && <button type="button" className="button" disabled={busy} onClick={() => run("paused")}>{t("conversation.leftoverPause")}</button>}
            {status !== "active" && status !== "budgetLimited" && <button type="button" className="button" disabled={busy} onClick={() => run("active")}>{t("conversation.codexGoalResume")}</button>}
            <button type="button" className="button" disabled={busy} onClick={() => run(null)}>{t("conversation.codexGoalClear")}</button>
          </div>
        </>}
      </PopButton>
    </div>
  );
}
