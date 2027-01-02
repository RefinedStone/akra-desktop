import { afterEach, describe, expect, it, vi } from "vitest";
import { MODEL_LIST_TIMEOUT_MS, NEW_THREAD, NextTurnSettingsController, TERMINAL_SETTINGS, matchingSandboxChoice } from "../src/renderer/session/nextTurnSettings";

const model = (name = "model-a", efforts = ["low", "high"]) => ({
  model: name, displayName: name.toUpperCase(), hidden: false,
  supportedReasoningEfforts: efforts.map((reasoningEffort) => ({ reasoningEffort, description: reasoningEffort })),
  defaultReasoningEffort: efforts[0] ?? "none", isDefault: false,
});
const page = (data = [model()], nextCursor: string | null = null) => ({ data, nextCursor });
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((complete) => { resolve = complete; });
  return { promise, resolve };
}
afterEach(() => vi.useRealTimers());

describe("next turn model settings", () => {
  it("reads all model pages and uses the server's supported effort names", async () => {
    const list = vi.fn().mockResolvedValueOnce(page([model()], "next")).mockResolvedValueOnce(page([model("model-b", ["future-effort"])]));
    const settings = new NextTurnSettingsController(list);
    settings.connectionChanged(true);
    await settings.refresh();
    expect(list.mock.calls).toEqual([[{ limit: 100, includeHidden: false }], [{ limit: 100, includeHidden: false, cursor: "next" }]]);
    settings.setModel("t", "model-b");
    expect(settings.prepare("t").params).toEqual({ model: "model-b", effort: "future-effort" });
    expect(() => settings.setEffort("t", "invented")).toThrow("지원하는");
    settings.dispose();
  });

  it("follows the terminal without an effort, also after the list changes, and sends the one that a person chose", async () => {
    const list = vi.fn().mockResolvedValueOnce(page([model(TERMINAL_SETTINGS, ["xhigh", "low"]), model("opus", ["high", "low"])]))
      .mockResolvedValueOnce(page([model(TERMINAL_SETTINGS, ["low", "xhigh"]), model("opus", ["high", "low"])]));
    const settings = new NextTurnSettingsController(list);
    settings.connectionChanged(true);
    settings.observeSnapshot("t", "opus", "low");
    await settings.refresh();
    settings.setModel("t", TERMINAL_SETTINGS);
    expect(settings.prepare("t").params).toEqual({ model: TERMINAL_SETTINGS });
    await settings.refresh();
    expect(settings.prepare("t").params).toEqual({ model: TERMINAL_SETTINGS });
    settings.setEffort("t", "low");
    expect(settings.prepare("t").params).toEqual({ model: TERMINAL_SETTINGS, effort: "low" });
    settings.setModel("t", "opus");
    expect(settings.prepare("t").params).toEqual({ model: "opus", effort: "high" });
    settings.dispose();
  });

  it("steps the effort one level, stops at the ends, and drops the choice at the current value", async () => {
    const settings = new NextTurnSettingsController(vi.fn().mockResolvedValue(page([model("model-a", ["low", "medium", "high"]), model("model-b", ["low", "high"])])));
    settings.connectionChanged(true);
    settings.observeSnapshot("t", "model-a", "medium");
    settings.stepEffort("t", 1);
    expect(settings.prepare("t").params).toEqual({});
    await settings.refresh();
    const after = (...steps: Array<1 | -1>) => { for (const step of steps) settings.stepEffort("t", step); return settings.prepare("t").params; };
    expect(after(1)).toEqual({ effort: "high" });
    expect(after(1)).toEqual({ effort: "high" });
    expect(after(-1)).toEqual({});
    expect(after(-1, -1)).toEqual({ effort: "low" });
    settings.setModel("t", "model-b");
    expect(after(1)).toEqual({ model: "model-b", effort: "high" });
    settings.observeSnapshot("gone", "model-a", "retired-effort");
    settings.stepEffort("gone", 1);
    expect(settings.prepare("gone").params).toEqual({ effort: "low" });
    settings.dispose();
  });

  it("starts a new thread from the Codex defaults and moves the choice to its first turn", async () => {
    const read = vi.fn<(cwd: string | null) => Promise<unknown>>();
    const settings = new NextTurnSettingsController(vi.fn().mockResolvedValue(page([model(), { ...model("model-b"), isDefault: true }])), read);
    const config = (values: object) => {
      read.mockResolvedValueOnce({ config: { model: null, model_reasoning_effort: null, approval_policy: null, sandbox_mode: null, ...values } });
      return settings.loadDefaults("/w");
    };
    settings.connectionChanged(true);
    await config({});
    expect(settings.snapshot(NEW_THREAD).current).toEqual({ model: null, effort: null });
    await settings.refresh();
    expect(settings.snapshot(NEW_THREAD).current).toEqual({ model: "model-b", effort: "low" });
    await config({ model: "model-a", model_reasoning_effort: "high", approval_policy: "on-request", sandbox_mode: "workspace-write", sandbox_workspace_write: { writable_roots: ["/w"], network_access: true } });
    expect(settings.snapshot(NEW_THREAD)).toMatchObject({ current: { model: "model-a", effort: "high" },
      currentPolicy: { approvalPolicy: "on-request", sandbox: { type: "workspaceWrite", writableRoots: ["/w"], networkAccess: true } } });

    settings.setEffort(NEW_THREAD, "low");
    settings.setPolicy(NEW_THREAD, "sandbox", "readOnly");
    expect(settings.validationReason(NEW_THREAD)).toBeNull();
    settings.adopt("t", settings.snapshot(NEW_THREAD));
    settings.observeSnapshot("t", "model-a", "high", undefined, { approvalPolicy: "on-request", sandbox: { type: "workspaceWrite", writableRoots: [], networkAccess: false, excludeTmpdirEnvVar: false, excludeSlashTmp: false } });
    expect(settings.prepare("t").params).toEqual({ effort: "low", sandboxPolicy: { type: "readOnly", networkAccess: false } });
    expect(settings.prepare(NEW_THREAD).params).toEqual({});
    read.mockRejectedValueOnce(new Error("unknown method"));
    await settings.loadDefaults("/w");
    expect(settings.snapshot(NEW_THREAD).current).toBeNull();

    const slow = deferred<unknown>();
    read.mockReturnValueOnce(slow.promise);
    const first = settings.loadDefaults("/slow");
    await config({ model: "model-a" });
    slow.resolve({ config: { model: "model-b" } });
    await first;
    expect(settings.snapshot(NEW_THREAD).current?.model).toBe("model-a");
    settings.dispose();
  });

  it("asks again when the new thread has less permission than its defaults said, and keeps a newer choice", async () => {
    const settings = new NextTurnSettingsController(vi.fn(), async () => ({ config: { approval_policy: "on-request", sandbox_mode: "workspace-write" } }));
    settings.connectionChanged(true);
    await settings.loadDefaults("/w");
    settings.setPolicy(NEW_THREAD, "sandbox", "dangerFullAccess");
    settings.confirmWiderPolicy(NEW_THREAD);
    await settings.loadDefaults("/w");
    expect(settings.needsPolicyConsent(NEW_THREAD)).toBe(false);
    await settings.loadDefaults("/other");
    expect(settings.needsPolicyConsent(NEW_THREAD)).toBe(true);
    settings.setPolicy(NEW_THREAD, "sandbox", "workspaceWrite");
    const chosen = settings.snapshot(NEW_THREAD);
    settings.setPolicy(NEW_THREAD, "sandbox", "readOnly");
    settings.adopt("t", chosen);
    settings.observeSnapshot("t", "model-a", "low", undefined, { approvalPolicy: "on-request", sandbox: { type: "readOnly", networkAccess: false } });
    expect(settings.needsPolicyConsent("t")).toBe(true);
    expect(settings.snapshot(NEW_THREAD).policyDraft.sandbox).toBe("readOnly");
    // 확인은 고른 값에 대한 것이다. 이미 확인했으면 스레드를 만든 뒤에 같은 값을 다시 묻지 않는다.
    settings.adopt("t", { ...chosen, policyDraft: { ...chosen.policyDraft, widerConfirmed: true } });
    expect(settings.needsPolicyConsent("t")).toBe(false);
    settings.dispose();
  });

  it("removes a used permission from the new-thread screen even when the model changed meanwhile", async () => {
    const settings = new NextTurnSettingsController(vi.fn().mockResolvedValue(page()));
    settings.connectionChanged(true);
    await settings.refresh();
    settings.setPolicy(NEW_THREAD, "sandbox", "dangerFullAccess");
    settings.confirmWiderPolicy(NEW_THREAD);
    const chosen = settings.snapshot(NEW_THREAD);
    settings.setModel(NEW_THREAD, "model-a");
    settings.adopt("t", chosen);
    expect(settings.prepare("t").params).toEqual({ sandboxPolicy: { type: "dangerFullAccess" } });
    expect(settings.prepare(NEW_THREAD).params).toEqual({ model: "model-a", effort: "low" });
    settings.dispose();
  });

  it("gives a refused choice back to the new-thread screen and asks for a wider permission again", async () => {
    const settings = new NextTurnSettingsController(vi.fn().mockResolvedValue(page()), async () => ({ config: { approval_policy: "on-request", sandbox_mode: "workspace-write" } }));
    settings.connectionChanged(true);
    await settings.refresh();
    await settings.loadDefaults("/w");
    settings.setModel(NEW_THREAD, "model-a");
    settings.setPolicy(NEW_THREAD, "sandbox", "readOnly");
    const narrow = settings.snapshot(NEW_THREAD);
    const emptied = settings.adopt("t", narrow);
    // 답을 기다리는 동안 폴더를 바꿔도 글과 함께 남은 선택이다.
    await settings.loadDefaults("/other");
    settings.giveBack(narrow, emptied);
    expect(settings.prepare(NEW_THREAD).params).toEqual({ model: "model-a", effort: "low", sandboxPolicy: { type: "readOnly", networkAccess: false } });

    settings.setPolicy(NEW_THREAD, "sandbox", "dangerFullAccess");
    settings.confirmWiderPolicy(NEW_THREAD);
    const wide = settings.snapshot(NEW_THREAD);
    settings.giveBack(wide, settings.adopt("t", wide));
    expect(settings.needsPolicyConsent(NEW_THREAD)).toBe(true);
    settings.dispose();
  });

  it("keeps what the user chose after the first message was sent, also when that is the default", async () => {
    const settings = new NextTurnSettingsController(vi.fn().mockResolvedValue(page()), async () => ({ config: { approval_policy: "on-request", sandbox_mode: "workspace-write" } }));
    settings.connectionChanged(true);
    await settings.refresh();
    await settings.loadDefaults("/w");
    const send = () => {
      settings.setModel(NEW_THREAD, "model-a");
      settings.setPolicy(NEW_THREAD, "sandbox", "dangerFullAccess");
      const chosen = settings.snapshot(NEW_THREAD);
      return { chosen, emptied: settings.adopt("t", chosen) };
    };
    const first = send();
    settings.setPolicy(NEW_THREAD, "sandbox", "readOnly");
    settings.giveBack(first.chosen, first.emptied);
    expect(settings.prepare(NEW_THREAD).params).toEqual({ model: "model-a", effort: "low", sandboxPolicy: { type: "readOnly", networkAccess: false } });

    const second = send();
    settings.setPolicy(NEW_THREAD, "sandbox", "readOnly");
    settings.reset(NEW_THREAD);
    settings.giveBack(second.chosen, second.emptied);
    expect(settings.prepare(NEW_THREAD).params).toEqual({});
    settings.dispose();
  });

  it("does not replace a newer list with a late response", async () => {
    const old = deferred<unknown>(); const recent = deferred<unknown>();
    const list = vi.fn().mockReturnValueOnce(old.promise).mockReturnValueOnce(recent.promise);
    const settings = new NextTurnSettingsController(list);
    settings.connectionChanged(true);
    const first = settings.refresh(); const second = settings.refresh();
    recent.resolve(page([model("new")])); await second;
    old.resolve(page([model("old")])); await first;
    expect(settings.catalogSnapshot().models.map((entry) => entry.model)).toEqual(["new"]);
    settings.dispose();
  });

  it("marks a timed-out catalog unavailable and ignores its late response", async () => {
    vi.useFakeTimers();
    const pending = deferred<unknown>();
    const settings = new NextTurnSettingsController(() => pending.promise);
    settings.connectionChanged(true);
    const loading = settings.refresh();
    await vi.advanceTimersByTimeAsync(MODEL_LIST_TIMEOUT_MS); await loading;
    expect(settings.catalogSnapshot().phase).toBe("failed");
    pending.resolve(page()); await Promise.resolve();
    expect(settings.catalogSnapshot().phase).toBe("failed");
    expect(settings.prepare("t").params).toEqual({});
    settings.dispose();
  });

  it("keeps inheritance usable when model/list is unsupported or malformed", async () => {
    const list = vi.fn().mockRejectedValueOnce(new Error("unknown method")).mockResolvedValueOnce(page([{
      ...model(), defaultReasoningEffort: "missing",
    }]));
    const settings = new NextTurnSettingsController(list);
    settings.connectionChanged(true);
    await settings.refresh();
    expect(settings.catalogSnapshot().error).toContain("unknown method");
    expect(settings.prepare("t").params).toEqual({});
    await settings.refresh();
    expect(settings.catalogSnapshot().phase).toBe("failed");
    expect(() => settings.setModel("t", "model-a")).toThrow("지원 목록");
    settings.dispose();
  });

  it("retains an invalid draft after the support list changes and blocks dispatch", async () => {
    const list = vi.fn().mockResolvedValueOnce(page()).mockResolvedValueOnce(page([model("model-a", ["low"])]));
    const settings = new NextTurnSettingsController(list);
    settings.connectionChanged(true); await settings.refresh();
    settings.setModel("t", "model-a"); settings.setEffort("t", "high");
    await settings.refresh();
    expect(settings.snapshot("t").draft.effort).toBe("high");
    expect(() => settings.prepare("t")).toThrow("지원 목록");
    settings.reset("t");
    expect(settings.prepare("t").params).toEqual({});
    settings.dispose();
  });

  it("separates host and thread drafts and fences accepted responses across reconnect", async () => {
    const first = new NextTurnSettingsController(async () => page());
    const second = new NextTurnSettingsController(async () => page());
    first.connectionChanged(true); second.connectionChanged(true);
    await first.refresh(); await second.refresh();
    first.observeSnapshot("same", "model-a", "low");
    first.setModel("same", "model-a");
    const captured = first.prepare("same");
    expect(first.prepare("other").params).toEqual({});
    expect(second.prepare("same").params).toEqual({});
    first.connectionChanged(false); first.accepted(captured);
    expect(first.snapshot("same").draft.model).toBe("model-a");
    expect(first.snapshot("same").current).toBeNull();
    expect(() => first.prepare("same")).toThrow("모델 목록");
    first.dispose(); second.dispose();
  });

  it("consumes only the sent draft and keeps the accepted settings as the current ones", async () => {
    const settings = new NextTurnSettingsController(async () => page());
    settings.connectionChanged(true); await settings.refresh();
    settings.observeSnapshot("t", "model-a", "low");
    settings.setEffort("t", "high");
    settings.accepted(settings.prepare("t"));
    // 바꾸지 않은 값은 남는다.
    expect(settings.snapshot("t").current).toEqual({ model: "model-a", effort: "high" });
    expect(settings.snapshot("t").currentSource).toBe("snapshot");
    settings.setModel("t", "model-a");
    const sent = settings.prepare("t");
    settings.setEffort("t", "high");
    settings.accepted(sent);
    expect(settings.snapshot("t").draft.effort).toBe("high");
    expect(settings.snapshot("t").current).toEqual({ model: "model-a", effort: "low" });
    const next = settings.prepare("t");
    settings.observeNotification("t", "model-a", "high");
    const confirmedRevision = settings.snapshot("t").currentRevision;
    settings.accepted(next);
    expect(settings.snapshot("t").draft).toEqual({ model: null, effort: null });
    expect(settings.snapshot("t").current).toEqual({ model: "model-a", effort: "high" });
    expect(settings.snapshot("t").currentRevision).toBe(confirmedRevision);
    settings.dispose();
  });

  it("keeps a newer settings notification ahead of an older resume snapshot", () => {
    const settings = new NextTurnSettingsController(async () => page());
    settings.connectionChanged(true);
    const revision = settings.snapshot("t").currentRevision;
    settings.observeNotification("t", "new", "high");
    settings.observeSnapshot("t", "old", "low", revision);
    expect(settings.snapshot("t").current).toEqual({ model: "new", effort: "high" });
    settings.dispose();
  });

  it.each(["ack-first", "resume-first"])("invalidates a resume snapshot overlapping an accepted model (%s)", async (order) => {
    const settings = new NextTurnSettingsController(async () => page([model("model-a"), model("model-b")]));
    settings.connectionChanged(true); await settings.refresh();
    settings.observeSnapshot("t", "model-a", "low");
    settings.setModel("t", "model-b");
    const sent = settings.prepare("t");
    const pendingResumeRevision = settings.snapshot("t").currentRevision;
    if (order === "resume-first") settings.observeSnapshot("t", "model-a", "low", pendingResumeRevision);
    settings.accepted(sent);
    if (order === "ack-first") settings.observeSnapshot("t", "model-a", "low", pendingResumeRevision);
    expect(settings.snapshot("t").current).toEqual(sent.params);
    expect(settings.snapshot("t").currentRevision).toBeGreaterThan(pendingResumeRevision);
    settings.dispose();
  });

  it("sends a narrower policy once without consent and asks again before a wider one", () => {
    const settings = new NextTurnSettingsController(async () => page());
    settings.connectionChanged(true);
    settings.observeSnapshot("t", "model-a", "low", undefined, { approvalPolicy: "on-request", sandbox: { type: "workspaceWrite", writableRoots: [], networkAccess: false, excludeTmpdirEnvVar: false, excludeSlashTmp: false } });
    settings.setPolicy("t", "approvalPolicy", "untrusted");
    settings.setPolicy("t", "sandbox", "readOnly");
    expect(settings.needsPolicyConsent("t")).toBe(false);
    const sent = settings.prepare("t");
    expect(sent.params).toEqual({ approvalPolicy: "untrusted", sandboxPolicy: { type: "readOnly", networkAccess: false } });
    settings.accepted(sent);
    expect(settings.snapshot("t").policyDraft).toEqual({ approvalPolicy: null, sandbox: null, mode: null, widerConfirmed: false });
    expect(settings.snapshot("t").currentPolicy).toEqual({ approvalPolicy: "untrusted", sandbox: { type: "readOnly", networkAccess: false }, mode: null });
    expect(settings.snapshot("t").currentSource).toBe("accepted");
    expect(settings.prepare("t").params).toEqual({});
    settings.setPolicy("t", "sandbox", "workspaceWrite");
    expect(settings.needsPolicyConsent("t")).toBe(true);
    settings.reset("t");
    settings.observeNotification("t", "model-a", "low", { approvalPolicy: "on-failure", sandbox: { type: "future" } });
    expect(settings.snapshot("t").currentPolicy).toEqual({ approvalPolicy: null, sandbox: null, mode: null });
    settings.dispose();
  });

  it("changes plan mode before the turn and keeps it for the later turns", () => {
    const settings = new NextTurnSettingsController(async () => page());
    settings.connectionChanged(true);
    settings.setPolicy("t", "mode", "plan");
    expect(() => settings.prepare("t")).toThrow("모델을 아직 몰라서");
    settings.observeSnapshot("t", "model-a", "low", undefined, { collaborationMode: { mode: "default" } });
    const sent = settings.prepare("t");
    expect(sent.collaborationMode).toEqual({ mode: "plan", settings: { model: "model-a", reasoning_effort: "low", developer_instructions: null } });
    expect(sent.params).toEqual({});
    const applied = settings.modeApplied(sent);
    // 바꾸기 전에 시작한 조회의 늦은 응답은 옛 방식을 담는다.
    settings.observeSnapshot("t", "model-a", "low", sent.currentRevision, { collaborationMode: { mode: "default" } });
    expect(settings.snapshot("t").currentPolicy.mode).toBe("plan");
    // 전송 뒤에 온 알림만 받아들인 설정을 이긴다.
    settings.accepted({ ...applied, params: { effort: "high" } });
    expect(settings.snapshot("t").current).toEqual({ model: "model-a", effort: "high" });
    // 다시 보내도 바꿀 것이 없다. 다른 설정을 바꿔 보내도 계획 모드는 남는다.
    settings.setPolicy("t", "approvalPolicy", "untrusted");
    settings.confirmWiderPolicy("t");
    const next = settings.prepare("t");
    expect(next.collaborationMode).toBeNull();
    settings.accepted(next);
    expect(settings.snapshot("t").currentPolicy.mode).toBe("plan");
    // 끄는 동안 다시 계획 모드를 고르면 그것은 다음 턴의 선택이다. 화면은 지금 값을 고른 것을 null 로 적는다.
    settings.setPolicy("t", "mode", "default");
    const off = settings.prepare("t");
    settings.setPolicy("t", "mode", null);
    settings.modeApplied(off);
    expect(settings.snapshot("t").currentPolicy.mode).toBe("default");
    expect(settings.prepare("t").collaborationMode?.mode).toBe("plan");
    // 서버가 모르는 방식은 미확인이다.
    settings.observeSnapshot("t", "model-a", "low", undefined, { collaborationMode: { mode: "future" } });
    expect(settings.snapshot("t").currentPolicy.mode).toBeNull();
    settings.dispose();
  });

  it("treats a sandbox as the current choice only when every restriction is the same", () => {
    const base = { type: "workspaceWrite" as const, writableRoots: [], networkAccess: false, excludeTmpdirEnvVar: false, excludeSlashTmp: false };
    expect(matchingSandboxChoice(base)).toBe("workspaceWrite");
    expect(matchingSandboxChoice({ ...base, networkAccess: true })).toBeNull();
    expect(matchingSandboxChoice({ ...base, writableRoots: ["/work/other"] })).toBeNull();
    expect(matchingSandboxChoice({ ...base, excludeSlashTmp: true })).toBeNull();
    expect(matchingSandboxChoice({ type: "readOnly", networkAccess: true })).toBeNull();
    expect(matchingSandboxChoice({ type: "dangerFullAccess" })).toBe("dangerFullAccess");
    expect(matchingSandboxChoice(null)).toBeNull();
  });

  it("blocks a wider or unknown-baseline policy until the user confirms it", () => {
    const settings = new NextTurnSettingsController(async () => page());
    settings.connectionChanged(true);
    settings.setPolicy("t", "sandbox", "readOnly");
    expect(settings.validationReason("t")).toContain("넓은 권한");
    settings.observeSnapshot("t", "model-a", "low", undefined, { approvalPolicy: "untrusted", sandbox: { type: "readOnly", networkAccess: false } });
    expect(settings.needsPolicyConsent("t")).toBe(false);
    settings.setPolicy("t", "approvalPolicy", "never");
    expect(() => settings.prepare("t")).toThrow("넓은 권한");
    settings.confirmWiderPolicy("t");
    expect(settings.prepare("t").params).toEqual({ approvalPolicy: "never", sandboxPolicy: { type: "readOnly", networkAccess: false } });
    settings.setPolicy("t", "sandbox", "dangerFullAccess");
    expect(settings.needsPolicyConsent("t")).toBe(true);
    settings.observeSnapshot("t", "model-a", "low", undefined, { approvalPolicy: "never", sandbox: { type: "workspaceWrite", writableRoots: [], networkAccess: false, excludeTmpdirEnvVar: false, excludeSlashTmp: true } });
    settings.setPolicy("t", "sandbox", "workspaceWrite");
    expect(settings.needsPolicyConsent("t")).toBe(true);
    expect(() => settings.setPolicy("t", "sandbox", "externalSandbox")).toThrow("정책 값");
    settings.setPolicy("t", "sandbox", "readOnly");
    settings.setModel("t", null);
    expect(settings.prepare("t").params).toEqual({ approvalPolicy: "never", sandboxPolicy: { type: "readOnly", networkAccess: false } });
    settings.reset("t");
    expect(settings.prepare("t").params).toEqual({});
    settings.dispose();
  });

  it("rejects repeated pagination cursors and late responses from an old connection", async () => {
    const list = vi.fn().mockResolvedValueOnce(page([], "same")).mockResolvedValueOnce(page([], "same"));
    const settings = new NextTurnSettingsController(list);
    settings.connectionChanged(true); await settings.refresh();
    expect(settings.catalogSnapshot().error).toContain("반복");
    const pending = deferred<unknown>(); list.mockReturnValueOnce(pending.promise);
    const loading = settings.refresh(); settings.connectionChanged(false);
    pending.resolve(page()); await loading;
    expect(settings.catalogSnapshot().phase).toBe("offline");
    settings.dispose();
  });

  it("does not reactivate a disconnected catalog after a late initialize response", () => {
    const settings = new NextTurnSettingsController(async () => page());
    const initializing = settings.connectionChanged(false);
    settings.connectionChanged(false);
    settings.connectionChanged(true, initializing);
    expect(settings.catalogSnapshot().phase).toBe("offline");
    settings.dispose();
  });
});
