// 시안 A · 두 단계: 제품이 이 모양이다 (`work/IssueCreationPanel.tsx`). 그래서 제품의 화면을 그대로 보인다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";

export function IssueA({ children }: VariantProps) {
  return <>{children}</>;
}
