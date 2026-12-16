// 시안 A · 대화 안의 카드: 맡긴 일이 그 대화의 끝에 카드로 붙고, 진행에 따라 바뀐다. 하위 작업은 보이지 않는다.
// core: 위임 상태, 결과 글, 사용량 변화. 하위 작업 목록과 P5 는 화면에 쓰지 않는다 (M0-2 는 검증에만 쓴다).
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { DotEntry } from "../entry";
import { clock, coreAt, usageText } from "../core";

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
        <span className="muted" style={{ marginLeft: "auto" }}>akra-worker · {clock(delegation.created_at)} 보냄</span>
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
          <button type="button" className="button primary">결과로 이어서 대화하기</button>
        </>
      )}
    </div>
  );
}
