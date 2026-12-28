// 시안 A · 찾아서 쓰기 먼저: 제품이 이 모양이다 (`skills/SkillsPanel.tsx`). 그래서 제품의 패널을 그대로 보인다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";

export function SkillsA({ children }: VariantProps) {
  return <>{children}</>;
}
