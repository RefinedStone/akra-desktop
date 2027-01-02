// 시안 A · 결정 먼저: 제품이 이 모양이다 (`kernel/IssuePanel.tsx`, `kernel/IssueDetail.tsx`). 그래서 제품의 화면을 그대로 보인다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";

export function IssuePanelA({ children }: VariantProps) {
  return <>{children}</>;
}
