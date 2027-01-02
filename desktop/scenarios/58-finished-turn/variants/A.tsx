// 시안 A · 한 줄: 제품이 이 모양이다 (`ConversationView.tsx` 의 `Work`). 그래서 제품의 화면을 그대로 보인다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";

export function WorkA({ children }: VariantProps) {
  return <>{children}</>;
}
