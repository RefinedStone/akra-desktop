import { AKRA_WORK_METHODS, ENGINES, type Engine, type EngineSettings, type EnginesResult, type ModelChoice, type UpdateEnginesParams } from "../../shared/akraWork";
import { t } from "../../shared/i18n";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { NextTurnSettingsController } from "../session/nextTurnSettings";

export const MODEL_STAGES = ["plan", "split", "build", "review", "explore", "research", "read"] as const;
export type ModelStage = typeof MODEL_STAGES[number];

type Request = (method: string, params: unknown) => Promise<unknown>;
export interface EngineDot { readonly id: string; readonly name: string }
export interface EngineSettingsState {
  readonly phase: "offline" | "idle" | "loading" | "ready" | "unavailable" | "failed";
  readonly value: EnginesResult | null;
  readonly changing: boolean;
  readonly error: string | null;
  readonly dots: readonly EngineDot[];
  readonly dotsUnavailable: boolean;
}
export const EMPTY_ENGINE_SETTINGS: EngineSettingsState = {
  phase: "offline", value: null, changing: false, error: null, dots: [], dotsUnavailable: false,
};
const object = (value: unknown): Record<string, unknown> | null => value !== null && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : null;
const text = (value: unknown): value is string => typeof value === "string" && value.trim().length > 0;
const engines = (value: unknown): value is Engine[] => Array.isArray(value) && value.every(each => ENGINES.includes(each)) && new Set(value).size === value.length;

/** A malformed reply must never present an enabled authorization switch. */
export function parseEngineSettings(value: unknown): EnginesResult {
  const result = object(value), settings = object(result?.settings), plan = object(settings?.plan);
  const stages = object(settings?.stages);
  if (!result || !settings || !engines(result.ready) || !engines(settings.on)
      || !settings.on.every(engine => (result.ready as Engine[]).includes(engine))
      || !(settings.dotId === null || text(settings.dotId))
      || settings.on.includes("dot") && !text(settings.dotId)
      || settings.stages !== undefined && (!stages || !Object.entries(stages).every(([role, value]) => {
        const choice = object(value);
        return MODEL_STAGES.some(stage => stage !== "plan" && stage === role)
          && choice && text(choice.model) && text(choice.effort);
      }))
      || !(settings.plan === null || plan && text(plan.model) && text(plan.effort))) {
    throw new Error(t("engineSettings.invalid"));
  }
  return { settings: { on: [...settings.on], dotId: settings.dotId as string | null,
    ...(stages && { stages: stages as NonNullable<EngineSettings["stages"]> }),
    plan: plan ? { model: plan.model as string, effort: plan.effort as string } : null }, ready: [...result.ready] };
}

function parseDots(value: unknown): EngineDot[] {
  const dots = object(value)?.dots;
  if (!Array.isArray(dots)) throw new Error(t("engineSettings.dotsUnavailable"));
  return dots.flatMap(value => {
    const dot = object(value);
    return dot && text(dot.id) && text(dot.displayName) && text(dot.messagingRoomId) && dot.paused !== true
      ? [{ id: dot.id, name: dot.displayName }] : [];
  });
}

/** Gateway is the authority. Opening this panel only reads; updates require a user's action. */
export class EngineSettingsController {
  readonly models: NextTurnSettingsController;
  private state = EMPTY_ENGINE_SETTINGS;
  private epoch = 0;
  private generation = 0;
  private readonly listeners = new Set<() => void>();
  constructor(private readonly request: Request) {
    this.models = new NextTurnSettingsController(params => request("model/list", params));
  }
  snapshot = (): EngineSettingsState => this.state;
  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };
  private set(state: Partial<EngineSettingsState>): void {
    this.state = { ...this.state, ...state };
    for (const listener of this.listeners) listener();
  }
  connectionChanged(connected: boolean, expectedEpoch?: number): number {
    if (expectedEpoch !== undefined && this.epoch !== expectedEpoch) return this.epoch;
    this.epoch++;
    this.generation++;
    this.models.connectionChanged(false);
    this.set({ ...EMPTY_ENGINE_SETTINGS, phase: connected ? "idle" : "offline" });
    return this.epoch;
  }
  async refresh(): Promise<void> {
    if (this.state.phase === "offline" || this.state.changing) return;
    const generation = ++this.generation;
    this.models.connectionChanged(false);
    this.set({ phase: "loading", error: null, value: null, dots: [], dotsUnavailable: true });
    try {
      const value = parseEngineSettings(await this.request(AKRA_WORK_METHODS.readEngines, {}));
      if (generation !== this.generation) return;
      this.set({ phase: "ready", value });
      // The catalogue's independent failure disables only the corresponding picker.
      this.refreshModels(value);
      try {
        const dots = parseDots(await this.request("akra/dots/list", {}));
        if (generation === this.generation) this.set({ dots, dotsUnavailable: false });
      } catch {
        if (generation === this.generation) this.set({ dots: [], dotsUnavailable: true });
      }
    } catch (error) {
      if (generation !== this.generation) return;
      this.set({ phase: error instanceof JsonRpcError && error.code === -32601 ? "unavailable" : "failed",
        value: null, error: t("engineSettings.readFailed") });
    }
  }
  private refreshModels(value: EnginesResult): void {
    // Only Codex accepts host model overrides. A dot owns its own model.
    const allowed = value.settings.on.includes("codex");
    this.models.connectionChanged(allowed);
    if (allowed) void this.models.refresh();
  }
  async selectStage(stage: ModelStage, choice: ModelChoice | null): Promise<void> {
    if (stage === "plan") return this.update({ plan: choice });
    const stages = { ...this.state.value?.settings.stages };
    if (choice) stages[stage] = choice;
    else delete stages[stage];
    return this.update({ stages });
  }
  async update(change: Partial<EngineSettings>): Promise<void> {
    const current = this.state.value;
    if (this.state.phase !== "ready" || !current || this.state.changing) return;
    const choices = [change.plan];
    for (const stage of MODEL_STAGES) {
      if (stage === "plan") continue;
      const choice = change.stages?.[stage];
      if (choice && choice !== current.settings.stages?.[stage]) choices.push(choice);
    }
    for (const choice of choices) {
      if (!choice) continue;
      const catalog = this.models.catalogSnapshot();
      if (!current.settings.on.includes("codex") || change.on || change.dotId !== undefined
          || catalog.phase !== "ready" || !catalog.models.some(model => model.model === choice.model
            && model.efforts.some(effort => effort.value === choice.effort))) return;
    }
    const epoch = this.epoch;
    this.set({ changing: true, error: null });
    const params: UpdateEnginesParams = { ...current.settings, ...change, expected: current.settings };
    try {
      const value = parseEngineSettings(await this.request(AKRA_WORK_METHODS.updateEngines, params));
      if (epoch !== this.epoch) return;
      if (current.settings.on.includes("codex") !== value.settings.on.includes("codex")) this.refreshModels(value);
      this.set({ value, changing: false });
    } catch (error) {
      if (epoch !== this.epoch) return;
      // A lost answer might have saved. Disable edits until a fresh read, never auto-retry a write.
      this.models.connectionChanged(false);
      this.set({ changing: false, value: null,
        phase: error instanceof JsonRpcError && error.code === -32601 ? "unavailable" : "failed",
        error: t(error instanceof JsonRpcError && error.code === -32009 ? "engineSettings.conflict" : "engineSettings.saveFailed") });
    }
  }
}
