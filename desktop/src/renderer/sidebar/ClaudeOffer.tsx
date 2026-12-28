// 이 PC 의 Claude Code 대화를 볼 수 있음을 한 번 알린다. Gateway 는 Claude Code 를 쓴 PC 에서만 그 host 를 내놓는다.
import { askConfirm } from "../design/askConfirm";
import { Icon } from "../design/icons";
import { CLAUDE_HOST } from "../session/desktopSession";
import { remoteHostKey, useDesktopStore } from "../session/desktopStore";
import { finishClaudeOffer, ON_WINDOWS, setRemoteHostWrites, useUiStore } from "../session/uiStore";

/** 켜기 전에 말하는 것이다. */
export const CLAUDE_HINT = `여기서 보내면 claude CLI 로 대화합니다. 그 계정의 사용량을 쓰고, 파일은 묻지 않고 고칩니다.${ON_WINDOWS
  ? " Windows 의 Claude Code 가 sandbox 를 켜지 못하면 보기와 찾기만 됩니다. 그때는 터미널에서 이어 가세요." : ""}`;

/** 켠 적이 있거나 닫았으면 다시 나오지 않는다. 그 뒤에는 설정에서 켠다. */
export function ClaudeOffer() {
  const offered = useDesktopStore((state) => remoteHostKey(state).split(",").includes(CLAUDE_HOST));
  // 이 줄이 생기기 전에 켠 사람은 끝낸 기록이 없다.
  const wanted = useUiStore((state) => !state.claudeOfferDone && !state.remoteWriteHosts.includes(CLAUDE_HOST));
  if (!offered || !wanted) return null;
  return (
    <div className="claude-offer" data-testid="claude-offer">
      <button type="button" className="nav-item" data-testid="claude-offer-open"
        onClick={async () => { if (await askConfirm(`터미널에서 한 Claude Code 대화를 사이드바에 함께 보입니다.\n${CLAUDE_HINT}\n설정에서 다시 끌 수 있습니다.`, "켜기")) setRemoteHostWrites(CLAUDE_HOST, true); }}>
        <Icon name="message" /><span>Claude Code 대화도 보기</span>
      </button>
      <button type="button" className="icon-button" title="닫기 (설정에서 켤 수 있습니다)" onClick={finishClaudeOffer}><Icon name="close" size={12} /></button>
    </div>
  );
}
