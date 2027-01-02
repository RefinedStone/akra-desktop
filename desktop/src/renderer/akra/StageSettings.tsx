import { useEffect, useState, useSyncExternalStore } from "react";
import { t } from "../../shared/i18n";
import type { ModelFailure } from "../../shared/akraWork";
import { MODEL_STAGES, type EngineSettingsController, type ModelStage } from "../views/engineSettings";

export function StageSettings({ source, failures = [] }: { source: EngineSettingsController; failures?: readonly ModelFailure[] }) {
  const [stage, setStage] = useState<ModelStage>("plan");
  const state = useSyncExternalStore(source.subscribe, source.snapshot);
  const catalog = useSyncExternalStore(source.models.subscribe, source.models.catalogSnapshot);
  useEffect(() => {
    if (state.phase === "idle") void source.refresh();
  }, [source, state.phase]);

  const settings = state.value?.settings;
  const visible = failures.filter((failure, i) => MODEL_STAGES.includes(failure.stage) &&
    failures.findIndex(other => other.stage === failure.stage && other.kind === failure.kind && other.reason === failure.reason) === i);
  const first = visible[0]?.stage;
  useEffect(() => {
    if (first) setStage(first);
  }, [first]);
  const choice = stage === "plan" ? settings?.plan : settings?.stages?.[stage];
  const models = catalog.models.filter(model => model.efforts.length);
  const selected = models.find(model => model.model === choice?.model);
  const supported = selected?.efforts.some(effort => effort.value === choice?.effort);
  const ready = state.phase === "ready" && !state.changing;
  const manualEnabled = ready && settings?.on.includes("codex") && catalog.phase === "ready";
  const canReset = ready && !!choice;
  const status = state.phase === "offline" ? t("engineSettings.offline")
    : state.phase === "unavailable" ? t("engineSettings.unavailable")
    : state.error ?? (!settings ? t("engineSettings.loading")
      : !settings.on.includes("codex") ? t("engineSettings.codexRequired")
      : catalog.phase === "failed" || catalog.phase === "ready" && !models.length ? t("engineSettings.modelsUnavailable")
      : choice && catalog.phase === "ready" && !supported ? t("engineSettings.savedPlanUnavailable") : null);

  const reason = (failure: ModelFailure) => {
    switch (failure.reason) {
      case "unavailable": return t("akra.modelFailure.unavailable");
      case "quota": return t("akra.modelFailure.quota");
      case "transient": return t("akra.modelFailure.transient");
      case "interrupted": return t("akra.modelFailure.interrupted");
      case "needs_human": return t("akra.modelFailure.needs_human");
      case "rejected": return t("akra.modelFailure.rejected");
      case "result_invalid": return t("akra.modelFailure.result_invalid");
      default: return t("akra.modelFailure.unknown");
    }
  };
  return <div className="akra-stage-settings" data-testid="akra-stage-settings">
    {visible.length > 0 && <div className="akra-model-failure" data-testid="akra-model-failure" role="status">
      {visible.map((failure, i) => <div key={i}>
        <button type="button" onClick={() => setStage(failure.stage)}>{t("akra.modelFailure.select", { stage: t(`engineSettings.${failure.stage}`) })}</button>
        <span>{t(failure.kind === "notSent" ? "akra.modelFailure.notSent" : failure.kind === "failed" ? "akra.modelFailure.failed" : "akra.modelFailure.uncertain")} {reason(failure)}</span>
      </div>)}
      <p>{t("akra.modelFailure.noRestart")}</p>
    </div>}
    <select aria-label={t("engineSettings.stage")} data-testid="akra-model-stage" value={stage}
      onChange={event => setStage(event.target.value as ModelStage)}>
      {MODEL_STAGES.map(key => <option key={key} value={key}>{t(`engineSettings.${key}`)}</option>)}
    </select>
    <select aria-label={t("engineSettings.stageModel")} data-testid="akra-stage-model"
      value={choice?.model ?? ""} disabled={!canReset && (!manualEnabled || !models.length)}
      onChange={event => {
        if (!event.target.value) {
          if (canReset) void source.selectStage(stage, null);
          return;
        }
        const model = models.find(each => each.model === event.target.value);
        if (manualEnabled && model) void source.selectStage(stage, { model: model.model, effort: model.defaultEffort ?? model.efforts[0]!.value });
      }}>
      <option value="">{t("engineSettings.stageModel")} · {settings ? t("engineSettings.auto") : "…"}</option>
      {choice && !selected && <option value={choice.model} disabled>{choice.model}</option>}
      {models.map(model => <option key={model.model} value={model.model} disabled={!manualEnabled}>{model.name}</option>)}
    </select>
    <select aria-label={t("engineSettings.stageEffort")} data-testid="akra-stage-effort"
      value={choice?.effort ?? ""} disabled={!canReset && (!manualEnabled || !selected)}
      onChange={event => {
        if (!event.target.value) {
          if (canReset) void source.selectStage(stage, null);
        } else if (manualEnabled && choice && selected?.efforts.some(effort => effort.value === event.target.value)) {
          void source.selectStage(stage, { ...choice, effort: event.target.value });
        }
      }}>
      <option value="">{t("engineSettings.stageEffort")} · {settings ? t("engineSettings.auto") : "…"}</option>
      {choice && !supported && <option value={choice.effort} disabled>{choice.effort}</option>}
      {selected?.efforts.map(effort => <option key={effort.value} value={effort.value} disabled={!manualEnabled}>{effort.value}</option>)}
    </select>
    {status && <span role={state.phase === "failed" ? "alert" : "status"}>{status}</span>}
    {(state.phase === "failed" || settings?.on.includes("codex") && status) &&
      <button type="button" disabled={state.changing} onClick={() => void source.refresh()}>{t("common.refresh")}</button>}
  </div>;
}
