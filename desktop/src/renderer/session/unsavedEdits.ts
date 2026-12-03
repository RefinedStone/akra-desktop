// 패널 안에만 있는 저장하지 않은 편집이다 (plan 36 §4.2). AI 가 패널을 바꾸면 그 편집이 사라지므로, 편집 화면이
// 열려 있는 동안 AI 의 패널 열기는 사람에게 넘긴다. 사람이 누른 버튼은 막지 않는다.
import { useEffect } from "react";

const holders = new Set<symbol>();

/** AI 의 패널 전환을 막는다. 돌려받은 함수로 푼다. 글 자체는 받지 않는다(민감 입력 경로). */
export function holdUnsavedEdits(): () => void {
  const holder = Symbol("unsaved-edits");
  holders.add(holder);
  return () => { holders.delete(holder); };
}

/** 이 컴포넌트가 붙어 있는 동안 AI 의 패널 전환을 막는다. */
export function useUnsavedEditsHold(): void {
  useEffect(() => holdUnsavedEdits(), []);
}

export function hasUnsavedEdits(): boolean {
  return holders.size > 0;
}
