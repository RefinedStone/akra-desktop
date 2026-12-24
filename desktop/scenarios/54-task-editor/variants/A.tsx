// 시안 A · 목록과 편집: 제품이 이 모양이다 (`kernel/TaskEditor.tsx`). 그래서 제품의 화면을 그대로 보인다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";

export function TaskA({ children }: VariantProps) {
  return <>{children}</>;
}
