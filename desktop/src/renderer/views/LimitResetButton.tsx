// 다 쓴 Codex 사용 한도를 지금 초기화하는 버튼이다. 계정에 초기화권이 있고 한도를 다 썼을 때만 보인다. 초기화권은 쓰면 돌아오지 않으므로 먼저 묻는다.
import { createContext, useContext, useState } from "react";

import { t } from "../../shared/i18n";
import { askConfirm } from "../design/askConfirm";
import { type LimitResetOutcome, limitReopened, limitUsedUp, usableResets, useAccountLimits } from "../session/accountLimits";
import { toast } from "../session/uiStore";

export const LimitResetContext = createContext<((accountId: string | null) => Promise<LimitResetOutcome>) | null>(null);

/** 초기화하지 않은 까닭이다. */
const NOT_RESET: Partial<Record<LimitResetOutcome, string>> = {
  nothingToReset: t("views.limitResetNothing"),
  noCredit: t("views.limitResetNone"),
  unread: t("views.limitResetUnread"),
  accountChanged: t("views.limitResetAccount"),
};

export function LimitResetButton({ className = "button" }: { className?: string }) {
  const resetLimit = useContext(LimitResetContext);
  const count = useAccountLimits(usableResets);
  const [busy, setBusy] = useState(false);
  if (!resetLimit || count === 0) return null;
  const press = async () => {
    const before = useAccountLimits.getState();
    if (!await askConfirm(t("views.askLimitReset", { count }), t("views.limitReset"))) return;
    setBusy(true);
    try {
      const outcome = await resetLimit(before.accountId);
      // 앞의 부탁에 대한 답이다. 지금 다 쓴 한도는 그대로이다.
      if (outcome === "alreadyRedeemed" && limitUsedUp(useAccountLimits.getState().snapshot)) throw new Error(outcome);
      const reason = NOT_RESET[outcome];
      if (reason) toast(reason);
      // 새 사용량을 읽어서 풀린 것을 알았으면 앱이 이미 알렸다.
      else if (!limitReopened(useAccountLimits.getState(), before)) toast(t("app.limitReset"));
    } catch (error) {
      toast(t("views.limitResetUnknown", { reason: error instanceof Error ? error.message : String(error) }));
    } finally {
      setBusy(false);
    }
  };
  return (
    <button type="button" className={className} disabled={busy} title={t("views.limitResetHint")} onClick={() => void press()} data-testid="limit-reset">
      {t("views.limitResetCount", { count })}
    </button>
  );
}
