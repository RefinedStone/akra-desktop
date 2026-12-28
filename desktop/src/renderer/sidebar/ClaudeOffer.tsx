// 이 PC 의 Claude Code 대화를 볼 수 있음을 한 번 알린다. Gateway 는 Claude Code 를 쓴 PC 에서만 그 host 를 내놓는다.
import { t } from "../../shared/i18n";
import { askConfirm } from "../design/askConfirm";
import { Icon } from "../design/icons";
import { CLAUDE_HOST } from "../session/desktopSession";
import { remoteHostKey, useDesktopStore } from "../session/desktopStore";
import { finishClaudeOffer, ON_WINDOWS, setRemoteHostWrites, useUiStore } from "../session/uiStore";

/** 켜기 전에 말하는 것이다. */
export const CLAUDE_HINT = [t("sidebar.claudeHint"),
  ON_WINDOWS && t("sidebar.claudeHintWindows")].filter(Boolean).join(" ");

/** 켠 적이 있거나 닫았으면 다시 나오지 않는다. 그 뒤에는 설정에서 켠다. */
export function ClaudeOffer() {
  const offered = useDesktopStore((state) => remoteHostKey(state).split(",").includes(CLAUDE_HOST));
  // 이 줄이 생기기 전에 켠 사람은 끝낸 기록이 없다.
  const wanted = useUiStore((state) => !state.claudeOfferDone && !state.remoteWriteHosts.includes(CLAUDE_HOST));
  if (!offered || !wanted) return null;
  return (
    <div className="claude-offer" data-testid="claude-offer">
      <button type="button" className="nav-item" data-testid="claude-offer-open"
        onClick={async () => { if (await askConfirm([t("sidebar.claudeOfferConfirm"), CLAUDE_HINT, t("sidebar.claudeOfferUndo")].join("\n"), t("common.turnOn"))) setRemoteHostWrites(CLAUDE_HOST, true); }}>
        <Icon name="message" /><span>{t("sidebar.claudeOffer")}</span>
      </button>
      <button type="button" className="icon-button" title={t("sidebar.claudeOfferClose")} onClick={finishClaudeOffer}><Icon name="close" size={12} /></button>
    </div>
  );
}
