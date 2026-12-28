// 모델이 준비한 commit 버튼 옆의 "AI 가 준비함" 표시이다 (plan 36 §5.5). 사람이 값을 보고 누른다. 그 surface 에서 AI 가
// 채운 칸의 수를 함께 보인다. 코드가 값을 바꾸거나 편집기가 다른 대상을 열면 준비를 푼다.
import { useEffect } from "react";
import { t } from "../../shared/i18n";
import { useAgentFills } from "./fill";
import { checkArmed, disarm, filledCount, useArmedAction, useArmedActions } from "./invoke";

export function AgentArmedMark({ name }: { name: string }) {
  const surface = name.slice(0, name.indexOf("/"));
  const armed = useArmedAction(name);
  const filled = useAgentFills((marks) => filledCount(surface, marks));
  // 부모가 다시 그릴 때마다 surface 의 칸과 대상이 준비한 때 그대로인지 본다.
  useEffect(() => { if (armed) checkArmed(surface); });
  useEffect(() => () => { if (useArmedActions.getState()[surface]?.action === name) disarm(surface); }, [name, surface]);
  if (!armed) return null;
  return (
    <span className="agent-armed-mark" role="status" data-testid="agent-armed-mark" data-name={name}>
      {t("agentUi.armed", { count: filled })}
    </span>
  );
}
