// 시안 A: 위 막대 아래에 확인할 것을 한 줄로 알린다. 없으면 아무것도 더하지 않는다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { coreAt } from "../core";

export function TopBarNotice({ stage, children }: VariantProps) {
  const { attention } = coreAt(stage);
  return (
    <>
      {children}
      {attention.length > 0 && (
        <div className="banner" data-testid="example-attention-banner">
          <span className="warning">확인할 것 {attention.length}개 · {attention[0]?.summary}</span>
        </div>
      )}
    </>
  );
}
