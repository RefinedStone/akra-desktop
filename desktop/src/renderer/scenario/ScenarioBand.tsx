// 시나리오 화면임을 알리는 띠이다. 캡처를 실제 동작으로 잘못 읽지 않게 항상 보인다 (plan 44 §5.3).
interface ScenarioBandProps {
  label: string;
  stages: readonly string[];
  current: string;
  /** 시안이 있으면 띠에서 바꾼다. 단계는 그대로이다. */
  variants: readonly { id: string; label: string }[];
  variant: string | null;
}

function goTo(key: "stage" | "variant", value: string): void {
  const query = new URLSearchParams(window.location.search);
  query.set(key, value);
  // 사람이 띠로 바꾸면 시안의 흐름(`play`)은 멈춘다. 그 단계를 그대로 본다.
  query.delete("play");
  window.location.search = query.toString();
}

// class 가 있으므로 앱의 단추 기본 모양(`design/app.css`)이 걸리지 않는다. 걸리면 흰 바탕에 흰 글이 된다.
const BUTTON = { className: "scenario-band-button", type: "button" } as const;

export function ScenarioBand({ label, stages, current, variants, variant }: ScenarioBandProps) {
  const index = stages.indexOf(current);
  const next = stages[index + 1];
  return (
    <div
      data-testid="scenario-band"
      role="status"
      style={{
        position: "fixed",
        top: 6,
        left: "50%",
        transform: "translateX(-50%)",
        zIndex: 2147483647,
        display: "flex",
        gap: 8,
        alignItems: "center",
        padding: "2px 10px",
        borderRadius: 999,
        background: "#b45309",
        color: "#fff",
        font: "600 12px/18px system-ui, sans-serif",
        whiteSpace: "nowrap",
        boxShadow: "0 1px 4px rgba(0, 0, 0, 0.3)",
      }}
    >
      <span>시나리오 · {label}</span>
      <span data-testid="scenario-stage">
        {current} ({index + 1}/{stages.length})
      </span>
      {next ? (
        <button {...BUTTON} onClick={() => goTo("stage", next)} style={{ font: "inherit", cursor: "pointer" }}>
          다음 단계
        </button>
      ) : null}
      {variants.map((each) => (
        <button
          key={each.id}
          {...BUTTON}
          data-testid="scenario-variant"
          aria-pressed={each.id === variant}
          onClick={() => goTo("variant", each.id)}
          style={{ font: "inherit", cursor: "pointer", fontWeight: each.id === variant ? 800 : 400, textDecoration: each.id === variant ? "underline" : "none" }}
        >
          {each.label}
        </button>
      ))}
    </div>
  );
}
