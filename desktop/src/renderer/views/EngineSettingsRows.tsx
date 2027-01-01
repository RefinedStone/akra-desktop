import { useEffect, useSyncExternalStore } from "react";
import { ENGINES, type Engine } from "../../shared/akraWork";
import { t, type Key } from "../../shared/i18n";
import type { ModelCatalog } from "../session/nextTurnSettings";
import { EMPTY_ENGINE_SETTINGS, type EngineSettingsController } from "./engineSettings";
import type { SettingRow } from "./SettingsDialog";
import "./engineSettings.css";

const subscribeNone = () => () => undefined;
const emptySettings = () => EMPTY_ENGINE_SETTINGS;
const EMPTY_MODELS: ModelCatalog = { phase: "offline", models: [], error: null };
const emptyModels = () => EMPTY_MODELS;
export const NAMES: Record<Engine, string> = { dot: "dot", codex: "Codex", claude: "Claude", tunnel: "Tunnel" };
const HINTS = { dot: "engineSettings.dotHint", codex: "engineSettings.codexHint", claude: "engineSettings.claudeHint", tunnel: "engineSettings.tunnelHint" } as const satisfies Record<Engine, Key>;

export function useEngineSettingsRows(source?: EngineSettingsController): SettingRow[] {
  const state = useSyncExternalStore(source?.subscribe ?? subscribeNone, source?.snapshot ?? emptySettings);
  const catalog = useSyncExternalStore(source?.models.subscribe ?? subscribeNone, source?.models.catalogSnapshot ?? emptyModels);
  const connected = state.phase !== "offline";
  useEffect(() => { if (connected) void source?.refresh(); }, [source, connected]);
  const ready = state.phase === "ready" && !state.changing;
  const settings = state.value?.settings;
  const selectedDot = state.dots.some(dot => dot.id === settings?.dotId);
  const models = catalog.models.filter(model => model.efforts.length > 0);
  const chosen = models.find(model => model.model === settings?.plan?.model);
  const availablePlan = !!chosen?.efforts.some(effort => effort.value === settings?.plan?.effort);
  const plan = settings?.plan;
  const savedPlanUnavailable = settings?.plan && catalog.phase === "ready" && !availablePlan;
  const auto = () => void source?.update({ plan: null });
  const status = state.phase === "unavailable" ? t("engineSettings.unavailable")
    : state.phase === "offline" ? t("engineSettings.offline")
      : state.phase === "loading" || state.phase === "idle" ? t("engineSettings.loading") : state.error;
  const rows: SettingRow[] = [{ id: "engines", group: "chat", label: t("engineSettings.title"), hint: t("engineSettings.hint"),
    control: <div className="engine-controls" data-testid="engine-settings">
      {status && <span role={state.phase === "failed" ? "alert" : "status"}>{status}</span>}
      <button type="button" disabled={!connected || state.changing || state.phase === "loading"} onClick={() => void source?.refresh()} data-testid="engine-refresh">{t("common.refresh")}</button>
    </div> }];
  for (const engine of ENGINES) {
    const supported = state.value?.ready.includes(engine) ?? (engine === "dot" || engine === "codex");
    const enabled = settings?.on.includes(engine) ?? false;
    rows.push({ id: `engine-${engine}`, group: "chat", label: NAMES[engine], hint: t(HINTS[engine]),
      control: supported ? <input type="checkbox" checked={enabled} aria-label={NAMES[engine]} data-testid={`engine-${engine}`}
        disabled={!ready || engine === "dot" && !enabled && !selectedDot}
        onChange={event => void source?.update({ on: event.target.checked ? [...settings!.on, engine] : settings!.on.filter(each => each !== engine) })} />
        : <span className="muted" data-testid={`engine-${engine}`}>{t("engineSettings.preparing")}</span> });
    if (engine === "dot") rows.push({ id: "engine-dot-choice", group: "chat", label: t("engineSettings.dotChoice"), hint: t("engineSettings.dotChoiceHint"),
      control: <div className="engine-controls">
        <select aria-label={t("engineSettings.dotChoice")} data-testid="engine-dot-choice" disabled={!ready || state.dotsUnavailable}
          value={settings?.dotId ?? ""} onChange={event => void source?.update({ dotId: event.target.value || null, on: settings!.on.filter(each => each !== "dot") })}>
          <option value="">{t("engineSettings.chooseDot")}</option>
          {settings?.dotId && !selectedDot && <option value={settings.dotId} disabled>{t("engineSettings.dotMissing")}</option>}
          {state.dots.map(dot => <option key={dot.id} value={dot.id}>{dot.name}</option>)}
        </select>
        {state.dotsUnavailable && <span role="status">{t("engineSettings.dotsUnavailable")}</span>}
      </div> });
  }
  rows.push({ id: "engine-plan", group: "chat", label: t("engineSettings.plan"), hint: t("engineSettings.planHint"), control:
    <div className="engine-controls" data-testid="engine-plan">
      {ready && !settings?.on.includes("codex") && <span role="status">{t("engineSettings.codexRequired")}</span>}
      {plan && settings?.on.includes("codex") && <>
        <select aria-label={t("engineSettings.model")} data-testid="engine-model" value={plan.model} disabled={!ready || catalog.phase !== "ready"}
          onChange={event => { const model = models.find(each => each.model === event.target.value)!; void source?.update({ plan: { model: model.model, effort: model.defaultEffort ?? model.efforts[0]!.value } }); }}>
          {!chosen && <option value={plan.model} disabled>{plan.model}</option>}
          {models.map(model => <option key={model.model} value={model.model}>{model.name}</option>)}
        </select>
        <select aria-label={t("engineSettings.effort")} data-testid="engine-effort" value={plan.effort} disabled={!ready || catalog.phase !== "ready"}
          onChange={event => void source?.update({ plan: { ...plan, effort: event.target.value } })}>
          {!availablePlan && <option value={plan.effort} disabled>{plan.effort}</option>}
          {chosen?.efforts.map(effort => <option key={effort.value} value={effort.value}>{effort.value}</option>)}
        </select>
      </>}
      <div className="segmented">
        <button type="button" className={!plan ? "selected" : undefined} aria-pressed={!plan} disabled={!ready} onClick={auto} data-testid="engine-plan-auto">{t("engineSettings.auto")}</button>
        <button type="button" className={plan ? "selected" : undefined} aria-pressed={!!plan} disabled={!ready || catalog.phase !== "ready" || !models.length} data-testid="engine-plan-manual"
          onClick={() => { if (plan) return; const model = models.find(each => each.isDefault) ?? models[0]!; void source?.update({ plan: { model: model.model, effort: model.defaultEffort ?? model.efforts[0]!.value } }); }}>{t("engineSettings.manual")}</button>
      </div>
      {savedPlanUnavailable && <span role="status" data-testid="engine-plan-unavailable">{t("engineSettings.savedPlanUnavailable")}</span>}
      {(catalog.phase === "failed" || catalog.phase === "ready" && !models.length) && <span role="status">{t("engineSettings.modelsUnavailable")}</span>}
    </div> });
  return rows;
}
