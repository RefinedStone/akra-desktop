// 시안 B: 본문 위에 확인할 것의 목록을 둔다. 없으면 없다고 말한다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { coreAt } from "../core";

export function MainList({ stage, children }: VariantProps) {
  const { attention } = coreAt(stage);
  return (
    <>
      <section data-testid="example-attention-list" style={{ margin: "48px 24px 0", padding: 12, border: "1px solid var(--line)", borderRadius: 8 }}>
        <strong>확인할 것</strong>
        {attention.length === 0 ? (
          <p className="muted">확인할 것이 없습니다.</p>
        ) : (
          <ul>
            {attention.map((item) => (
              <li key={item.id}>{item.summary}</li>
            ))}
          </ul>
        )}
      </section>
      {children}
    </>
  );
}
