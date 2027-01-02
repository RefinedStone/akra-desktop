import { useEffect, useRef, useState } from "react";
import { t } from "../../shared/i18n";
import { AgentFillMark } from "../agentUi/AgentFillMark";
import { Icon } from "../design/icons";
import { T } from "../design/T";
import type { TaskAcceptanceChannel, TaskAcceptanceCriterion } from "./protocol";
import "./taskCriteria.css";
import { isTaskVerificationRecipe } from "./taskVerificationRecipe";

const CHANNEL_LABEL: Record<TaskAcceptanceChannel, string> = {
  command: t("kernel.byCommand"), data: t("kernel.byData"), http: t("kernel.byHttp"), screen: t("kernel.byScreen"),
};

export interface TaskCriteriaEditorProps {
  value: TaskAcceptanceCriterion[];
  onChange(next: TaskAcceptanceCriterion[]): void;
  disabled?: boolean;
  idPrefix?: string;
  /**
   * 모델이 이 기준 칸을 보고 채우게 할 surface 이다 (plan 36 §5.3). 주지 않으면 data-agent-* 를 붙이지 않는다. 검증 채널은
   * 바꾸면 호스트 검증 값을 지우므로(조건 3) 붙이지 않는다.
   */
  agentSurface?: string;
}

/** 기준 내용은 사용자 입력이다. 새 기준은 명령으로 확인하는 것으로 시작하고 바로 글을 쓴다. */
export function TaskCriteriaEditor({ value, onChange, disabled = false, idPrefix = "task-criteria", agentSurface }: TaskCriteriaEditorProps) {
  const agentField = (field: string) => agentSurface ? { "data-agent-field": field } : {};
  const agentMark = (field: string, key: string) => agentSurface && <AgentFillMark name={agentSurface + "/" + field + "[" + key + "]"} />;
  const update = (index: number, patch: Partial<TaskAcceptanceCriterion>) =>
    onChange(value.map((criterion, at) => at === index ? { ...criterion, ...patch } : criterion));
  const last = useRef<HTMLTextAreaElement>(null);
  const [added, setAdded] = useState(false);
  useEffect(() => {
    if (!added) return;
    last.current?.focus();
    setAdded(false);
  }, [added]);
  return (
    <fieldset className="task-criteria" disabled={disabled} aria-label={t("kernel.criteria")}>
      <h3><T k="kernel.criteriaTitle" values={{ count: <span className="muted">{value.length}</span> }} /></h3>
      {value.map((criterion, index) => (
        <div className="task-criterion" key={criterion.id} data-testid="task-criterion" title={t("kernel.criterionId", { id: criterion.id })} {...(agentSurface ? { "data-agent-key": criterion.id } : {})}>
          <textarea id={idPrefix + "-scenario-" + index} aria-label={t("kernel.criterionNumber", { number: index + 1 })} value={criterion.scenario} rows={1} placeholder={t("kernel.criterionPlaceholder")}
            ref={index === value.length - 1 ? last : undefined}
            onChange={(event) => update(index, { scenario: event.target.value })} required {...agentField("scenario")} />
          <button type="button" className="icon-button" aria-label={t("kernel.criterionRemove", { number: index + 1 })} title={t("kernel.removeCriterion")}
            onClick={() => onChange(value.filter((_, at) => at !== index))}><Icon name="close" size={13} /></button>
          <div className="task-criterion-options">
            {agentMark("scenario", criterion.id)}
            <select aria-label={t("kernel.criterionMethod", { number: index + 1 })} value={criterion.channel} onChange={(event) => update(index, {
              channel: event.target.value as TaskAcceptanceChannel,
              verification_recipe: null,
            })}>
              {Object.entries(CHANNEL_LABEL).map(([channel, label]) => <option value={channel} key={channel}>{label}</option>)}
            </select>
            {criterion.channel === "command" && <select aria-label={t("kernel.criterionHost", { number: index + 1 })} value={criterion.verification_recipe ?? ""} {...agentField("recipe")}
              onChange={(event) => update(index, { verification_recipe: isTaskVerificationRecipe(event.target.value) ? event.target.value : null })}>
              <option value="">{t("kernel.recipeNone")}</option>
              <option value="git_diff_check_v1">{t("kernel.recipeDiff")}</option>
              <option value="repo_snapshot_test_v1">{t("kernel.recipeSnapshot")}</option>
              <option value="repo_git_grep_v1">{t("kernel.recipeGrep")}</option>
              <option value="repo_declared_command_v1">{t("kernel.recipeCommand")}</option>
            </select>}
            {criterion.channel === "command" && agentMark("recipe", criterion.id)}
            <label><input type="checkbox" checked={criterion.essential} {...agentField("essential")}
              onChange={(event) => update(index, { essential: event.target.checked })} />{t("kernel.required")}</label>
            {agentMark("essential", criterion.id)}
          </div>
        </div>
      ))}
      <button type="button" className="button" data-testid="task-criterion-add" onClick={() => {
        onChange([...value, { id: "criterion-" + crypto.randomUUID(), scenario: "", channel: "command", essential: true }]);
        setAdded(true);
      }}><Icon name="plus" size={13} />{t("kernel.addCriterion")}</button>
    </fieldset>
  );
}
