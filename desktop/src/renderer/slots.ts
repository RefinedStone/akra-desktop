// 기획의 시안을 끼우는 자리이다 (plan 44 §5.3). 제품에서는 표가 비어 있으므로 늘 기존 화면을 그린다.
// 시나리오 진입점만 표를 채운다. 그래서 제품 번들에 시안 코드가 없다. JSX 를 쓰지 않는다: node 쪽 시험도 이 타입을 읽는다.
import { createContext, createElement, Fragment, useContext, type ComponentType, type ReactNode } from "react";

// `conversation-end` 는 대화의 마지막 턴 뒤이고 `conversation-top` 은 대화 위의 줄이다. 제품은 두 자리를 비워 둔다:
// dot 일은 옆 패널에 있다 (plan 45 시안 B). `composer` 는 열린 대화의 입력창이다. `top-tools` 는 위 막대의 도구 단추들이고,
// `panel-tabs` 는 오른쪽 패널 머리의 탭들이다 (plan 48). `review-panel` 은 변경 패널의 내용이다 (plan 49). `goal-panel` 은 ChatGPT 대화
// 위의 목표 한 줄이다 (plan 51). `settings` 는 설정 창의 찾는 칸과 목록이다 (plan 52).
// `task-editor` 는 작업 편집 창이고 (plan 54) `issue-create` 는 새 이슈 화면이다 (plan 55). `issue-panel` 은 이슈 패널의 내용이다 (plan 56).
// `home-start` 는 새 스레드 화면의 제목 아래이다: 시작하기 전에 필요한 것을 보인다 (plan 57).
// `turn-work` 는 답이 나온 턴에서 답에 이르는 과정이다 (plan 58). `question-nav` 는 대화 위의 질문 한 줄이다 (plan 59).
// `kernel-panel` 은 Akra 패널의 내용이다 (plan 61). `git-graph` 는 그래프 패널의 내용이다 (plan 62). `skills-panel` 은 스킬 패널의 내용이다 (plan 63).
// `storage-panel` 은 저장 공간 패널의 내용이다 (plan 64).
const SLOT_NAMES = ["sidebar", "top-bar", "main", "right-panel", "conversation-end", "conversation-top", "composer", "top-tools", "panel-tabs", "review-panel", "goal-panel", "settings", "task-editor", "issue-create", "issue-panel", "home-start", "turn-work", "question-nav", "kernel-panel", "git-graph", "skills-panel", "storage-panel"] as const;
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
