// 시안 A · 할 일 한 목록: 제품이 이 모양이다 (`views/Fleet.tsx`). 그래서 제품의 화면을 그대로 보인다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";

export function FleetA({ children }: VariantProps) {
  return <>{children}</>;
}
