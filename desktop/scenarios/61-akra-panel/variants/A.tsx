// 시안 A · 확인할 것 먼저: 제품이 이 모양이다 (`kernel/KernelPanel.tsx`). 그래서 제품의 패널을 그대로 보인다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";

export function AkraPanelA({ children }: VariantProps) {
  return <>{children}</>;
}
