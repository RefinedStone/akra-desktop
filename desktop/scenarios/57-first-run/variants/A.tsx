// 시안 A · 준비 목록: 제품이 이 모양이다 (`views/StartChecks.tsx`). 그래서 제품의 화면을 그대로 보인다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";

export function StartA({ children }: VariantProps) {
  return <>{children}</>;
}
