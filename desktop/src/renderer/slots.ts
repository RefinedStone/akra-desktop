// 기획의 시안을 끼우는 자리이다 (plan 44 §5.3). 제품에서는 표가 비어 있으므로 늘 기존 화면을 그린다.
// 시나리오 진입점만 표를 채운다. 그래서 제품 번들에 시안 코드가 없다. JSX 를 쓰지 않는다: node 쪽 시험도 이 타입을 읽는다.
import { createContext, createElement, Fragment, useContext, type ComponentType, type ReactNode } from "react";

// `conversation-end` 는 대화의 마지막 턴 뒤이다. 제품은 그 대화에서 맡긴 dot 일의 카드를 그린다 (plan 43 시안 A).
// `conversation-top` 은 대화 위의 줄(dot 줄)이고, `composer` 는 열린 대화의 입력창이다 (plan 45).
export const SLOT_NAMES = ["sidebar", "top-bar", "main", "right-panel", "conversation-end", "conversation-top", "composer"] as const;
export type SlotName = (typeof SLOT_NAMES)[number];

/** 자리의 이름에서 시안으로 가는 표이다. 시안은 그 자리의 기존 화면(`children`)을 바꾸거나, 감싸거나, 옆에 더한다. */
export type SlotTable = { readonly [N in SlotName]?: ComponentType<{ children?: ReactNode }> };

export const SlotTableContext = createContext<SlotTable>({});

export function Slot({ name, children }: { name: SlotName; children?: ReactNode }) {
  const Variant = useContext(SlotTableContext)[name];
  if (!Variant) return createElement(Fragment, null, children);
  // 캡처가 시안 밖의 화면을 비교할 수 있게 표시한다. `display: contents` 라서 자리를 차지하지 않는다.
  return createElement("div", { "data-slot": name, style: { display: "contents" } }, createElement(Variant, null, children));
}
