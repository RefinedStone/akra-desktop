import type { BrowserWindow, MessageBoxOptions, MessageBoxReturnValue } from "electron";
import { describe, expect, it, vi } from "vitest";
import {
  EXECUTION_RECOVERY_PURPOSE,
  ExecutionRecoveryConsent,
  nativeExecutionRecoveryOwner,
  type NativeExecutionRecoveryChoice,
  type PreparedExecutionRecovery,
} from "../src/main/executionRecoveryConsent";

const BASE: PreparedExecutionRecovery = {
  purpose: EXECUTION_RECOVERY_PURPOSE,
  platform: "windows_local",
  candidateId: "PRIVATE_CANDIDATE_1234",
  basisDigest: "a".repeat(64),
  authorizationEpoch: "synthetic_epoch_before_01",
  executionId: "private-execution-Q7G3P6V4KD91",
  generation: 2,
  accountHint: "HF47AZ",
  pairedDeviceHint: "98GKQ",
  expiresAtMs: 66_000,
};
const SELECT = { executionId: BASE.executionId };
const RESTORED = { ...BASE, authorizationEpoch: "synthetic_epoch_restored_02" };

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
}

function harness(platform: NodeJS.Platform = "win32") {
  let now = 6_000;
  let current: PreparedExecutionRecovery | undefined = { ...BASE };
  let appOwns = true;
  let destroyed = false;
  const close = new AbortController();
  const window = { isDestroyed: () => destroyed } as BrowserWindow;
  let respond!: (answer: MessageBoxReturnValue) => void;
  const dialog = vi.fn((_window: BrowserWindow, _options: MessageBoxOptions) =>
    new Promise<MessageBoxReturnValue>((resolve) => { respond = resolve; }));
  const owner = nativeExecutionRecoveryOwner(window, close.signal, () => appOwns, dialog);
  const resolveCurrent = vi.fn(async (_selector: typeof SELECT, _signal: AbortSignal) => current);
  const consent = new ExecutionRecoveryConsent(owner, resolveCurrent, () => now, platform);
  return {
    consent, dialog, close, window, resolveCurrent,
    choose: (response = 0) => respond({ response, checkboxChecked: false }),
    getCurrent: () => current,
    setCurrent: (next?: PreparedExecutionRecovery) => { current = next; },
    setTime: (time: number) => { now = time; },
    dropOwner: () => { appOwns = false; },
    destroyWindow: () => { destroyed = true; },
    untilShown: () => vi.waitFor(() => expect(dialog).toHaveBeenCalledOnce()),
  };
}

describe("execution-specific native recovery consent (no issuer registered)", () => {
  it("defaults to cancel, displays only the exact masked scope, and hands off a real native choice once", async () => {
    const h = harness();
    const pending = h.consent.request(SELECT);
    await h.untilShown();
    const [window, options] = h.dialog.mock.calls[0]!;
    expect(window).toBe(h.window);
    expect(options).toMatchObject({ defaultId: 1, cancelId: 1, noLink: true, type: "question" });
    expect(options.detail).toContain("Q7G3P6V4KD91");
    expect(options.detail).toContain("HF47AZ");
    expect(options.detail).toContain("98GKQ");
    expect(options.detail).not.toContain("private-execution");
    expect(options.detail).not.toContain(BASE.candidateId);
    expect(options.detail).not.toContain(BASE.basisDigest);
    expect(options.detail).not.toContain(BASE.authorizationEpoch);
    expect(options.detail).toContain("만료되거나 무효화되면");
    expect(h.resolveCurrent).toHaveBeenCalledTimes(1);
    expect(await h.consent.request(SELECT)).toBeUndefined();

    h.choose();
    const choice = await pending;
    expect(h.resolveCurrent).toHaveBeenCalledTimes(2);
    expect(choice).toBeDefined();
    expect(JSON.stringify(choice)).toBe("{}");
    expect(await h.consent.take(structuredClone(choice!) as NativeExecutionRecoveryChoice)).toBeUndefined();
    expect(await harness().consent.take(choice!)).toBeUndefined();
    expect(await h.consent.take(choice!)).toEqual(BASE);
    expect(h.resolveCurrent).toHaveBeenCalledTimes(3);
    expect(await h.consent.take(choice!)).toBeUndefined();
  });

  it.each([
    ["absent origin/peer", undefined],
    ["missing authorization epoch", { ...BASE, authorizationEpoch: "" }],
    ["different exact selection", { ...BASE, executionId: "unknown-execution-987" }],
    ["other purpose", { ...BASE, purpose: "issue_confirmation" } as unknown as PreparedExecutionRecovery],
    ["unsupported platform", { ...BASE, platform: "remote" } as unknown as PreparedExecutionRecovery],
    ["account display injection", { ...BASE, accountHint: "fake@account" }],
    ["expired", { ...BASE, expiresAtMs: 6_000 }],
    ["overlong TTL", { ...BASE, expiresAtMs: 6001 + 15 * 60_000 }],
  ])("does not display or mint a choice for %s", async (_label, candidate) => {
    const h = harness();
    h.setCurrent(candidate);
    expect(await h.consent.request(SELECT)).toBeUndefined();
    expect(h.dialog).not.toHaveBeenCalled();
  });

  it.each([
    ["withdrawn or revoked", undefined],
    ["owner/account/host/peer or origin basis changed", { ...BASE, basisDigest: "b".repeat(64) }],
    ["restored ordinary scope but a different authorization epoch", RESTORED],
    ["different attempt candidate", { ...BASE, candidateId: "PRIVATE_CANDIDATE_5678" }],
    ["different generation", { ...BASE, generation: 3 }],
    ["different expiry", { ...BASE, expiresAtMs: BASE.expiresAtMs + 1 }],
  ])("re-reads current verified basis after the click and declines if %s", async (_label, candidate) => {
    const h = harness();
    const pending = h.consent.request(SELECT);
    await h.untilShown();
    h.setCurrent(candidate);
    h.choose();
    expect(await pending).toBeUndefined();
    expect(h.resolveCurrent).toHaveBeenCalledTimes(2);
  });

  it.each(["cancel", "close", "owner replaced", "window destroyed", "expiry", "clock rollback"])(
    "does not approve after %s", async (reason) => {
      const h = harness();
      const pending = h.consent.request(SELECT);
      await h.untilShown();
      if (reason === "close") {
        h.close.abort();
        expect(h.dialog.mock.calls[0]?.[1].signal?.aborted).toBe(true);
      }
      if (reason === "expiry") h.setTime(BASE.expiresAtMs);
      if (reason === "clock rollback") h.setTime(5_999);
      if (reason === "owner replaced") h.dropOwner();
      if (reason === "window destroyed") h.destroyWindow();
      h.choose(reason === "cancel" ? 1 : 0);
      expect(await pending).toBeUndefined();
    },
  );

  it("does not accept extra presented authority or start on an unsupported local OS", async () => {
    const unsupported = harness("linux");
    expect(await unsupported.consent.request(SELECT)).toBeUndefined();
    expect(unsupported.resolveCurrent).not.toHaveBeenCalled();
    expect(unsupported.dialog).not.toHaveBeenCalled();

    const h = harness();
    const pending = h.consent.request({ ...SELECT, approved: true, purpose: "issue", proof_id: "presented" } as typeof SELECT);
    await h.untilShown();
    expect(h.resolveCurrent.mock.calls[0]?.[0]).toEqual(SELECT);
    h.choose(1);
    expect(await pending).toBeUndefined();
  });

  it("bounds an uncooperative initial lookup without letting its late result clear a later prompt", async () => {
    vi.useFakeTimers();
    try {
      const h = harness();
      const firstLookup = deferred<PreparedExecutionRecovery>();
      const secondLookup = deferred<PreparedExecutionRecovery>();
      h.resolveCurrent.mockImplementationOnce(() => firstLookup.promise)
        .mockImplementationOnce(() => secondLookup.promise);

      const first = h.consent.request(SELECT);
      await vi.advanceTimersByTimeAsync(9_999);
      expect(h.resolveCurrent).toHaveBeenCalledTimes(1);
      expect(h.resolveCurrent.mock.calls[0]?.[1].aborted).toBe(false);
      await vi.advanceTimersByTimeAsync(1);
      expect(await first).toBeUndefined();
      expect(h.resolveCurrent.mock.calls[0]?.[1].aborted).toBe(true);

      const second = h.consent.request(SELECT);
      await vi.advanceTimersByTimeAsync(0);
      firstLookup.resolve(BASE);
      await vi.advanceTimersByTimeAsync(0);
      expect(h.dialog).not.toHaveBeenCalled();
      expect(await h.consent.request(SELECT)).toBeUndefined();
      expect(h.resolveCurrent).toHaveBeenCalledTimes(2);

      secondLookup.resolve(BASE);
      await vi.advanceTimersByTimeAsync(0);
      expect(h.dialog).toHaveBeenCalledOnce();
      h.choose();
      expect(await second).toBeDefined();
    } finally {
      vi.useRealTimers();
    }
  });

  it("bounds the entire prompt even if the platform dialog ignores cancellation; a late click is discarded", async () => {
    vi.useFakeTimers();
    try {
      const h = harness();
      const lateNative = deferred<MessageBoxReturnValue>();
      h.setCurrent({ ...BASE, expiresAtMs: 306_000 });
      h.dialog.mockImplementationOnce(() => lateNative.promise);
      const first = h.consent.request(SELECT);
      await vi.advanceTimersByTimeAsync(120_000);
      expect(await first).toBeUndefined();
      expect(h.dialog.mock.calls[0]?.[1].signal?.aborted).toBe(true);

      const second = h.consent.request(SELECT);
      await vi.advanceTimersByTimeAsync(0);
      lateNative.resolve({ response: 0, checkboxChecked: false });
      await vi.advanceTimersByTimeAsync(0);
      expect(h.resolveCurrent).toHaveBeenCalledTimes(2);
      expect(await h.consent.request(SELECT)).toBeUndefined();
      h.choose(1);
      expect(await second).toBeUndefined();
    } finally {
      vi.useRealTimers();
    }
  });

  it("bounds an uncooperative post-click lookup and discards a late matching result", async () => {
    vi.useFakeTimers();
    try {
      const h = harness();
      const recheck = deferred<PreparedExecutionRecovery>();
      const pending = h.consent.request(SELECT);
      await vi.advanceTimersByTimeAsync(0);
      h.resolveCurrent.mockImplementationOnce(() => recheck.promise);
      h.choose();
      await vi.advanceTimersByTimeAsync(10_000);
      expect(await pending).toBeUndefined();
      expect(h.resolveCurrent.mock.calls[1]?.[1].aborted).toBe(true);
      recheck.resolve(BASE);
      await vi.advanceTimersByTimeAsync(0);
      expect(h.dialog).toHaveBeenCalledOnce();
    } finally {
      vi.useRealTimers();
    }
  });

  it.each(["stale scope", "owner shutdown", "expiry", "revocation followed by restoration"])(
    "does not hand off a clicked choice after %s during the final live lookup", async (reason) => {
      const h = harness();
      const request = h.consent.request(SELECT);
      await h.untilShown();
      h.choose();
      const choice = (await request)!;
      expect(choice).toBeDefined();
      const handoff = deferred<void>();
      h.resolveCurrent.mockImplementationOnce(async () => {
        await handoff.promise;
        return h.getCurrent();
      });
      const taking = h.consent.take(choice);
      await vi.waitFor(() => expect(h.resolveCurrent).toHaveBeenCalledTimes(3));
      expect(await h.consent.take(choice)).toBeUndefined();

      if (reason === "stale scope") h.setCurrent({ ...BASE, basisDigest: "c".repeat(64) });
      if (reason === "expiry") h.setTime(BASE.expiresAtMs);
      if (reason === "revocation followed by restoration") {
        h.setCurrent();
        h.setCurrent(RESTORED);
      }
      if (reason === "owner shutdown") {
        h.close.abort();
        expect(await taking).toBeUndefined(); // The lookup still hasn't settled.
        expect(h.resolveCurrent.mock.calls[2]?.[1].aborted).toBe(true);
      }
      handoff.resolve();
      expect(await taking).toBeUndefined();
      expect(await h.consent.take(choice)).toBeUndefined();
    },
  );

  it("bounds an uncooperative final lookup at the original expiry without consuming a later choice", async () => {
    vi.useFakeTimers();
    try {
      const h = harness();
      h.setCurrent({ ...BASE, expiresAtMs: 6_050 });
      const first = h.consent.request(SELECT);
      await vi.advanceTimersByTimeAsync(0);
      h.choose();
      const choice = (await first)!;
      expect(choice).toBeDefined();
      const late = deferred<PreparedExecutionRecovery>();
      h.resolveCurrent.mockImplementationOnce(() => late.promise);
      const taking = h.consent.take(choice);
      await vi.advanceTimersByTimeAsync(50);
      expect(await taking).toBeUndefined();
      expect(h.resolveCurrent.mock.calls[2]?.[1].aborted).toBe(true);

      h.setCurrent(BASE);
      const second = h.consent.request(SELECT);
      await vi.advanceTimersByTimeAsync(0);
      late.resolve(BASE);
      await vi.advanceTimersByTimeAsync(0);
      h.choose();
      const next = (await second)!;
      expect(next).toBeDefined();
      expect(await h.consent.take(next)).toEqual(BASE);
      expect(await h.consent.take(choice)).toBeUndefined();
    } finally {
      vi.useRealTimers();
    }
  });

  it("declines a native decision if the scope was revoked before the one-use local handoff", async () => {
    const h = harness();
    const pending = h.consent.request(SELECT);
    await h.untilShown();
    h.choose();
    const choice = (await pending)!;
    expect(choice).toBeDefined();
    h.setCurrent();
    expect(await h.consent.take(choice)).toBeUndefined();
    h.setCurrent(BASE);
    expect(await h.consent.take(choice)).toBeUndefined();
  });
});
