// 시안 C · 창 전체: 제품이 이 모양이다 (`views/SettingsDialog.tsx`). 그래서 제품의 화면을 그대로 보인다.
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";

export function SettingsC({ children }: VariantProps) {
  return <>{children}</>;
}
