import { expect, test, vi } from "vitest";
import type { TunnelObservation } from "../src/shared/tunnelMonitor";
import type { AccountStatus } from "../src/renderer/work/delegationHints";
import { createTunnelRefresh } from "../src/renderer/work/tunnelRefresh";

const snapshot: TunnelObservation = {
  install: "ready", connection: "connected", chatLogin: "ready", delegation: "this_app", checkedAt: "fixture",
};
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(done => { resolve = done; });
  return { promise, resolve };
}

test("lease observation follows account acquisition and focus during loading queues one fresh read", async () => {
  const account = deferred<AccountStatus>();
  const first = deferred<TunnelObservation>();
  const readAccount = vi.fn<() => Promise<AccountStatus>>().mockReturnValueOnce(account.promise).mockResolvedValue("match");
  const observe = vi.fn().mockReturnValueOnce(first.promise).mockResolvedValue(snapshot);
  const publish = vi.fn();
  const reader = createTunnelRefresh({ observe }, readAccount, publish);
  reader.refresh();
  expect(observe).not.toHaveBeenCalled();
  account.resolve("login_required");
  await vi.waitFor(() => expect(observe).toHaveBeenCalledTimes(1));
  reader.refresh();
  reader.refresh();
  first.resolve({ ...snapshot, chatLogin: "login_required", delegation: "waiting" });
  await vi.waitFor(() => expect(publish).toHaveBeenLastCalledWith({ phase: "ready", observation: snapshot, account: "match" }));
  expect(observe).toHaveBeenCalledTimes(2);
  expect(publish.mock.calls).toEqual([[{ phase: "loading" }], [{ phase: "ready", observation: snapshot, account: "match" }]]);
  reader.dispose();
});

test("publishes the account status that the kernel gave", async () => {
  const publish = vi.fn();
  const reader = createTunnelRefresh({ observe: async () => snapshot }, async () => "login_required", publish);
  reader.refresh();
  await vi.waitFor(() => expect(publish).toHaveBeenLastCalledWith({ phase: "ready", observation: snapshot, account: "login_required" }));
  reader.dispose();
});

test("disposal prevents late publication; account errors do not hide host evidence", async () => {
  const first = deferred<TunnelObservation>();
  const observe = vi.fn().mockReturnValueOnce(first.promise).mockResolvedValue(snapshot);
  const publish = vi.fn();
  const reader = createTunnelRefresh({ observe }, async () => { throw new Error("account"); }, publish);
  reader.refresh();
  await vi.waitFor(() => expect(observe).toHaveBeenCalledTimes(1));
  reader.dispose();
  first.resolve(snapshot);
  await Promise.resolve();
  expect(publish.mock.calls).toEqual([[{ phase: "loading" }]]);
  const replacement = createTunnelRefresh({ observe }, async () => { throw new Error("account"); }, publish);
  replacement.refresh();
  await vi.waitFor(() => expect(publish).toHaveBeenLastCalledWith({ phase: "ready", observation: snapshot, account: "unknown" }));
  replacement.dispose();
});
