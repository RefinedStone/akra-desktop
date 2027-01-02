import { describe, expect, it, vi } from "vitest";
import { AKRA_WORK_METHODS, type EnginesResult } from "../../shared/akraWork";
import { JsonRpcError } from "../rpc/jsonRpcClient";
import { EngineSettingsController, parseEngineSettings } from "./engineSettings";

const defaults = (): EnginesResult => ({ settings: { on: ["codex"], dotId: null, plan: null }, ready: ["dot", "codex"] });
const model = { model: "fixture-model", displayName: "Fixture", supportedReasoningEfforts: [{ reasoningEffort: "fixture-effort", description: "Fixture effort" }], defaultReasoningEffort: "fixture-effort", isDefault: true };
const deferred = <T>() => { let resolve!: (value: T) => void; const promise = new Promise<T>(done => { resolve = done; }); return { resolve, promise }; };
const list = (method: string): unknown => method === "model/list" ? { data: [model], nextCursor: null }
  : method === "akra/dots/list" ? { dots: [{ id: "dot-a", displayName: "Dot A", messagingRoomId: "room-a", paused: false }] } : defaults();

describe("engine settings", () => {
  it("keeps overrides during a catalogue outage and accepts only Gateway resets on reconnect", async () => {
    const choice = { model: model.model, effort: model.defaultReasoningEffort };
    let saved: EnginesResult = { ...defaults(), settings: { ...defaults().settings, stages: { split: choice, build: choice } } };
    const request = vi.fn(async (method: string) => {
      if (method === "model/list") throw new Error("temporary");
      return method === AKRA_WORK_METHODS.readEngines ? saved : list(method);
    });
    const source = new EngineSettingsController(request);
    source.connectionChanged(true);
    await source.refresh();
    await vi.waitFor(() => expect(source.models.catalogSnapshot().phase).toBe("failed"));
    expect(source.snapshot().value).toEqual(saved);
    source.connectionChanged(false);
    saved = { ...saved, settings: { ...saved.settings, stages: { build: choice } } };
    source.connectionChanged(true);
    await source.refresh();
    expect(source.snapshot().value).toEqual(saved);
    expect(request.mock.calls.some(([method]) => method === AKRA_WORK_METHODS.updateEngines)).toBe(false);
  });
  it.each([true, false])("clears a stage when Codex permission is %s without a catalog, preserving grants and other choices", async allowed => {
    const choice = { model: model.model, effort: model.defaultReasoningEffort };
    const saved: EnginesResult = { ready: ["dot", "codex"], settings: {
      on: allowed ? ["codex", "dot"] : ["dot"], dotId: "dot-a", plan: choice,
      stages: { build: choice, review: choice },
    } };
    const expected = { ...saved.settings, stages: { build: choice } };
    const request = vi.fn(async (method: string) => {
      if (method === "model/list") throw new Error("temporary");
      if (method === AKRA_WORK_METHODS.updateEngines) return { ...saved, settings: expected };
      return method === AKRA_WORK_METHODS.readEngines ? saved : list(method);
    });
    const source = new EngineSettingsController(request);
    source.connectionChanged(true);
    await source.refresh();
    await vi.waitFor(() => expect(source.models.catalogSnapshot().phase).toBe(allowed ? "failed" : "offline"));
    await source.selectStage("review", { ...choice, model: "unverified" });
    expect(request.mock.calls.filter(([method]) => method === AKRA_WORK_METHODS.updateEngines)).toHaveLength(0);
    await source.selectStage("review", null);
    expect(request.mock.calls.filter(([method]) => method === AKRA_WORK_METHODS.updateEngines)).toHaveLength(1);
    expect(request).toHaveBeenLastCalledWith(AKRA_WORK_METHODS.updateEngines, { ...expected, expected: saved.settings });
    expect(source.snapshot().value?.settings).toEqual(expected);
  });
  it.each([-32009, -32603])("does not repeat a stage write after error %i", async code => {
    const request = vi.fn(async (method: string) => {
      if (method === AKRA_WORK_METHODS.updateEngines) throw new JsonRpcError(code, "failed");
      return list(method);
    });
    const source = new EngineSettingsController(request);
    source.connectionChanged(true);
    await source.refresh();
    await vi.waitFor(() => expect(source.models.catalogSnapshot().phase).toBe("ready"));
    await source.selectStage("review", { model: model.model, effort: "unsupported" });
    expect(source.snapshot().phase).toBe("ready");
    await source.selectStage("review", { model: model.model, effort: model.defaultReasoningEffort });
    expect(source.snapshot().phase).toBe("failed");
    await source.selectStage("review", null);
    await source.refresh();
    expect(request.mock.calls.filter(([method]) => method === AKRA_WORK_METHODS.updateEngines)).toHaveLength(1);
  });
  it("isolates host choices by permission and drops revoked and late results", async () => {
    const dotOnly: EnginesResult = { ...defaults(), settings: { on: ["dot"], dotId: "dot-a", plan: null } };
    let permissions = defaults();
    const old = deferred<unknown>();
    let page = old.promise;
    const request = vi.fn(async (method: string) => method === AKRA_WORK_METHODS.readEngines ? permissions
      : method === "model/list" ? page : list(method));
    const source = new EngineSettingsController(request);
    source.connectionChanged(true);
    await source.refresh();
    source.connectionChanged(false);
    permissions = dotOnly;
    page = Promise.resolve({ data: [{ ...model, model: "second-host" }], nextCursor: null });
    source.connectionChanged(true);
    await source.refresh();
    old.resolve({ data: [model], nextCursor: null });
    await new Promise(resolve => setTimeout(resolve, 0));
    expect(source.models.catalogSnapshot().models).toEqual([]);
    expect(request.mock.calls.filter(([method]) => method === "model/list")).toHaveLength(1);
    permissions = defaults();
    await source.refresh();
    await vi.waitFor(() => expect(source.models.catalogSnapshot().models.map(m => m.model)).toEqual(["second-host"]));
    permissions = dotOnly;
    await source.refresh();
    expect(source.models.catalogSnapshot().models).toEqual([]);
    await source.update({ plan: { model: "second-host", effort: model.defaultReasoningEffort } });
    expect(request.mock.calls.some(([method]) => method === AKRA_WORK_METHODS.updateEngines)).toBe(false);
  });
  it("recovers after an outage and rejects hidden models and unsupported efforts", async () => {
    let failed = true;
    const request = vi.fn(async (method: string) => {
      if (method !== "model/list") return list(method);
      if (failed) throw new Error("temporary");
      return { data: [model, { ...model, model: "secret", hidden: true }], nextCursor: null };
    });
    const source = new EngineSettingsController(request);
    source.connectionChanged(true);
    await source.refresh();
    await vi.waitFor(() => expect(source.models.catalogSnapshot().phase).toBe("failed"));
    failed = false;
    await source.refresh();
    await vi.waitFor(() => expect(source.models.catalogSnapshot().models.map(m => m.model)).toEqual([model.model]));
    await source.update({ plan: { model: "secret", effort: model.defaultReasoningEffort } });
    await source.update({ plan: { model: model.model, effort: "unsupported" } });
    expect(request.mock.calls.some(([method]) => method === AKRA_WORK_METHODS.updateEngines)).toBe(false);
  });
  it("preserves stage choices for compare-and-set and rejects malformed overrides", () => {
    const stages = { review: { model: "fixture", effort: "high" } };
    const read = (value: unknown) => parseEngineSettings({ ...defaults(), settings: { ...defaults().settings, stages: value } });
    expect(read(stages).settings.stages).toEqual(stages);
    expect(() => read({ review: { model: "fixture" } })).toThrow();
    expect(() => read({ plan: stages.review })).toThrow();
  });
  it("rejects malformed authorization and preserves exact valid settings", () => {
    expect(parseEngineSettings(defaults())).toEqual(defaults());
    for (const settings of [null, { ...defaults().settings, on: ["dot"] }, { ...defaults().settings, on: ["tunnel"] }, { ...defaults().settings, on: ["codex", "codex"] }, { ...defaults().settings, dotId: " " }, { ...defaults().settings, plan: { model: "x" } }]) {
      expect(() => parseEngineSettings({ ...defaults(), settings })).toThrow();
    }
  });
  it("does nothing before connected and before a panel requests a read", async () => {
    const request = vi.fn(async () => defaults());
    const source = new EngineSettingsController(request);
    await source.refresh();
    source.connectionChanged(true);
    expect(request).not.toHaveBeenCalled();
    expect(source.snapshot().value).toBeNull();
  });
  it("treats an old Gateway as unavailable without breaking other reads", async () => {
    const request = vi.fn(async () => { throw new JsonRpcError(-32601, "not found"); });
    const source = new EngineSettingsController(request);
    source.connectionChanged(true);
    await source.refresh();
    expect(source.snapshot().phase).toBe("unavailable");
    expect(request.mock.calls).toHaveLength(1);
  });
  it("uses model/list and explicit dot IDs without granting or sending on read", async () => {
    const request = vi.fn(async (method: string) => list(method));
    const source = new EngineSettingsController(request);
    source.connectionChanged(true);
    await source.refresh();
    expect(source.snapshot().value).toEqual(defaults());
    expect(source.snapshot().dots).toEqual([{ id: "dot-a", name: "Dot A" }]);
    await vi.waitFor(() => expect(source.models.catalogSnapshot().models[0]?.efforts[0]?.value).toBe("fixture-effort"));
    expect(request.mock.calls.map(([method]) => method)).toEqual([AKRA_WORK_METHODS.readEngines, "model/list", "akra/dots/list"]);
  });
  it("sends the displayed state as a CAS guard and accepts only the server response", async () => {
    const request = vi.fn(async (method: string, params: unknown) => method === AKRA_WORK_METHODS.updateEngines
      ? { ...defaults(), settings: { ...defaults().settings, dotId: "dot-a" } } : list(method));
    const source = new EngineSettingsController(request);
    source.connectionChanged(true); await source.refresh();
    await source.update({ dotId: "dot-a" });
    expect(request).toHaveBeenLastCalledWith(AKRA_WORK_METHODS.updateEngines, { ...defaults().settings, dotId: "dot-a", expected: defaults().settings });
    expect(source.snapshot().value?.settings.on).toEqual(["codex"]);
  });
  it("never retries uncertain writes and requires refresh after conflict", async () => {
    const request = vi.fn(async (method: string) => {
      if (method === AKRA_WORK_METHODS.updateEngines) throw new JsonRpcError(-32009, "stale");
      return list(method);
    });
    const source = new EngineSettingsController(request);
    source.connectionChanged(true); await source.refresh();
    await source.update({ on: [] });
    await source.update({ on: ["dot"] });
    expect(source.snapshot().phase).toBe("failed");
    expect(source.snapshot().value).toBeNull();
    expect(request.mock.calls.filter(([method]) => method === AKRA_WORK_METHODS.updateEngines)).toHaveLength(1);
    await source.refresh(); expect(source.snapshot().phase).toBe("ready");
  });
  it("does not accept delayed settings after disconnect or stale initialization", async () => {
    const pending = deferred<unknown>();
    const source = new EngineSettingsController(() => pending.promise);
    const old = source.connectionChanged(true);
    const reading = source.refresh();
    source.connectionChanged(false);
    source.connectionChanged(true, old);
    pending.resolve({ ...defaults(), settings: { on: ["dot"], dotId: "dot-a", plan: null } });
    await reading;
    expect(source.snapshot().phase).toBe("offline");
    expect(source.snapshot().value).toBeNull();
  });
  it("rejects overlapping edits and delayed write results from an old connection", async () => {
    const pending = deferred<unknown>();
    const request = vi.fn(async (method: string) => method === AKRA_WORK_METHODS.updateEngines ? pending.promise : list(method));
    const source = new EngineSettingsController(request);
    source.connectionChanged(true); await source.refresh();
    const saving = source.update({ on: [] });
    await source.update({ dotId: "dot-a" });
    source.connectionChanged(false); source.connectionChanged(true);
    pending.resolve(defaults()); await saving;
    expect(source.snapshot().phase).toBe("idle");
    expect(source.snapshot().value).toBeNull();
    expect(request.mock.calls.filter(([method]) => method === AKRA_WORK_METHODS.updateEngines)).toHaveLength(1);
  });
  it("isolates a failed model or dot list from usable settings", async () => {
    const source = new EngineSettingsController(async method => {
      if (method !== AKRA_WORK_METHODS.readEngines) throw new Error("list unavailable");
      return defaults();
    });
    source.connectionChanged(true); await source.refresh();
    expect(source.snapshot().phase).toBe("ready");
    expect(source.snapshot().dotsUnavailable).toBe(true);
    await vi.waitFor(() => expect(source.models.catalogSnapshot().phase).toBe("failed"));
  });
  it("preserves the server manual choice when the independent model list omits it", async () => {
    const saved = { ...defaults(), settings: { ...defaults().settings,
      plan: { model: "saved-but-missing", effort: "high" } } };
    const request = vi.fn(async (method: string) => method === "model/list"
      ? { data: [], nextCursor: null } : method === "akra/dots/list" ? list(method) : saved);
    const source = new EngineSettingsController(request);
    source.connectionChanged(true); await source.refresh();
    await vi.waitFor(() => expect(source.models.catalogSnapshot().phase).toBe("ready"));
    expect(source.snapshot().value).toEqual(saved);
    expect(request.mock.calls.some(([method]) => method === AKRA_WORK_METHODS.updateEngines)).toBe(false);
    await source.update({ on: [] });
    expect(request).toHaveBeenLastCalledWith(AKRA_WORK_METHODS.updateEngines, {
      ...saved.settings, on: [], expected: saved.settings,
    });
  });
  it("reads all model pages without accepting partial catalogue results", async () => {
    const source = new EngineSettingsController(async (method, params) => method === "model/list"
      ? { data: [model], nextCursor: "repeat" } : list(method));
    source.connectionChanged(true); await source.refresh();
    await vi.waitFor(() => expect(source.models.catalogSnapshot().phase).toBe("failed"));
    expect(source.models.catalogSnapshot().models).toEqual([]);
  });
});
