// 시안 A · 대화 안의 카드: 맡긴 일이 그 대화의 끝에 카드로 붙고, 진행에 따라 바뀐다. 하위 작업은 보이지 않는다.
// core: 위임 상태, 결과 글, 사용량 변화. 하위 작업 목록과 P5 는 화면에 쓰지 않는다 (M0-2 는 검증에만 쓴다).
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { DotEntry } from "../entry";
import { coreAt, sentText, usageText } from "../core";

/**
 * "결과로 이어서 대화하기" 이다: 결과 글을 인용으로 이 대화의 입력창 초안에 넣고 입력창으로 간다. 앱의 인용(`quoteIntoDraft`)과
 * 같은 길이다. 앱 모듈은 `window.akra` 를 놓은 뒤에 읽어야 하므로 누를 때 읽는다 (그때는 앱이 이미 읽었다).
 */
async function continueWithResult(text: string): Promise<void> {
  const [{ useDesktopStore }, { setDraft, useUiStore }, { threadDraftKey }, { appendQuote }] = await Promise.all([
    import("../../../src/renderer/session/desktopStore"),
    import("../../../src/renderer/session/uiStore"),
    import("../../../src/renderer/conversation/threadDraftKey"),
    import("../../../src/renderer/conversation/quote"),
  ]);
  const threadId = useDesktopStore.getState().openThreadId;
  if (!threadId) return;
  const key = threadDraftKey(threadId);
  setDraft(key, appendQuote(useUiStore.getState().drafts[key] ?? "", text));
  requestAnimationFrame(() => document.querySelector<HTMLTextAreaElement>('[data-testid="composer-input"]')?.focus());
}

export function TopBarA(props: VariantProps) {
  return <DotEntry {...props} />;
}

export function ConversationCard({ stage, goTo }: VariantProps) {
  const { delegation, result } = coreAt(stage);
  if (!delegation) return null;
  const blocked = delegation.state === "awaiting_human";
  const done = delegation.state === "succeeded";
  const badge = blocked ? ["badge badge-bad", "확인 필요"] : done ? ["badge badge-ok", "결과 도착"] : ["badge", "dot 이 일하는 중"];
  return (
    <div data-testid="dot-card-a" style={{ margin: "8px 0 24px", padding: 14, border: "1px solid var(--line-strong)", borderRadius: "var(--radius-l)", background: "var(--bg-elevated)" }}>
      <div style={{ display: "flex", alignItems: "center", gap: 8, marginBottom: 8 }}>
        <strong>dot 에 맡긴 일</strong>
        <span className={badge[0]}>{badge[1]}</span>
        <span className="muted" style={{ marginLeft: "auto" }}>akra-worker · {sentText(delegation)}</span>
      </div>
      {blocked && (
        <>
          <p style={{ margin: "0 0 8px" }}>보내지 않았습니다. dot 의 계정이 이 Codex 계정과 다릅니다.</p>
          <p className="muted" style={{ margin: "0 0 10px" }}>dot 앱에서 같은 계정으로 바꾼 뒤 다시 맡기세요.</p>
          <button type="button" className="button" data-testid="dot-retry" onClick={() => goTo?.("sent", true)}>다시 맡기기</button>
        </>
      )}
      {!blocked && !done && <p style={{ margin: 0 }}>dot 이 일을 받았습니다. 끝나면 결과가 이 자리에 옵니다.</p>}
      {done && (
        <>
          <p style={{ margin: "0 0 8px" }}>{result}</p>
          <p className="muted" style={{ margin: "0 0 10px" }}>{usageText(delegation)}</p>
          <button type="button" className="button primary" data-testid="dot-continue" onClick={() => result && void continueWithResult(result)}>
            결과로 이어서 대화하기
          </button>
        </>
      )}
    </div>
  );
}
