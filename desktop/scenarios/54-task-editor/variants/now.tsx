// 지금 화면이다. 단계의 작업을 고른 채로 연다. `result` 단계는 접힌 결과를 펼친다. 고른 뒤에 지운다.
import { cloneElement, type ReactElement, useEffect } from "react";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { EDIT_TASK, RESULT_TASK } from "../core";

export function TaskNow({ stage, children }: VariantProps) {
  useEffect(() => {
    if (stage !== "result") return;
    document.querySelector<HTMLDetailsElement>('[data-testid="task-result"]')!.open = true;
  }, [stage]);
  const initialTaskId = stage === "edit" ? EDIT_TASK : stage === "result" ? RESULT_TASK : undefined;
  return cloneElement(children as ReactElement<{ initialTaskId?: string }>, { initialTaskId });
}
