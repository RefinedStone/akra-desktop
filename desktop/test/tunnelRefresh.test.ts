import { expect, test, vi } from "vitest";
import type { TunnelObservation } from "../src/shared/tunnelMonitor";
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
  const account = deferred<string>();
  const first = deferred<TunnelObservation>();
  const readAccount = vi.fn().mockReturnValueOnce(account.promise).mockResolvedValue("match");
  const observe = vi.fn().mockReturnValueOnce(first.promise).mockResolvedValue(snapshot);
  const publish = vi.fn();
  const reader = createTunnelRefresh({ observe }, readAccount, publish);
  reader.refresh();
  expect(observe).not.toHaveBeenCalled();
  account.resolve("로그인 필요");
  await vi.waitFor(() => expect(observe).toHaveBeenCalledTimes(1));
  reader.refresh();
  reader.refresh();
  first.resolve({ ...snapshot, chatLogin: "login_required", delegation: "waiting" });
  await vi.waitFor(() => expect(publish).toHaveBeenLastCalledWith({ phase: "ready", observation: snapshot, account: "match" }));
  expect(observe).toHaveBeenCalledTimes(2);
  expect(publish.mock.calls).toEqual([[{ phase: "loading" }], [{ phase: "ready", observation: snapshot, account: "match" }]]);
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
