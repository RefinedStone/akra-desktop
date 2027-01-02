// 모델이 채운 칸 옆의 "AI 입력" 표시와 되돌리기이다 (plan 36 §5.4). 칸이 사라지거나, 값이 모델이 넣은 값과 달라지거나,
// 편집기가 다른 대상(`AgentElement.target`)을 열면 표시도 지운다.
import { useEffect } from "react";
import { t } from "../../shared/i18n";
import { checkFillMark, clearFillMark, undoFill, useAgentFills } from "./fill";

export function AgentFillMark({ name }: { name: string }) {
  const marked = useAgentFills((marks) => name in marks);
  // 부모가 다시 그릴 때마다(코드가 값을 바꿈, 다른 작업을 엶) 칸이 모델이 넣은 값과 대상 그대로인지 본다.
  useEffect(() => checkFillMark(name));
  useEffect(() => () => clearFillMark(name), [name]);
  if (!marked) return null;
  return (
    <span className="agent-fill-mark" data-testid="agent-fill-mark" data-name={name}>
      {t("agentUi.filled")}
      <button type="button" aria-label={t("agentUi.undoFill", { name })} onClick={() => undoFill(name)}>{t("common.undo")}</button>
    </span>
  );
}
