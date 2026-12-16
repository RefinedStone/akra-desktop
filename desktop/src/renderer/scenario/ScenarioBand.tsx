// 시나리오 화면임을 알리는 띠이다. 캡처를 실제 동작으로 잘못 읽지 않게 항상 보인다 (plan 44 §5.3).
interface ScenarioBandProps {
  label: string;
  stages: readonly string[];
  current: string;
}

function goToStage(stage: string): void {
  const query = new URLSearchParams(window.location.search);
  query.set("stage", stage);
  window.location.search = query.toString();
}

export function ScenarioBand({ label, stages, current }: ScenarioBandProps) {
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
        boxShadow: "0 1px 4px rgba(0, 0, 0, 0.3)",
      }}
    >
      <span>시나리오 · {label}</span>
      <span data-testid="scenario-stage">
        {current} ({index + 1}/{stages.length})
      </span>
      {next ? (
        <button type="button" onClick={() => goToStage(next)} style={{ font: "inherit", cursor: "pointer" }}>
          다음 단계
        </button>
      ) : null}
    </div>
  );
}
