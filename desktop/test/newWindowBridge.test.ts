import { expect, it, vi } from "vitest";
import type { AkraBridge } from "../src/shared/bridge";
import { IPC_CHANNELS } from "../src/shared/bridge";

const { send, exposeInMainWorld } = vi.hoisted(() => ({ send: vi.fn(), exposeInMainWorld: vi.fn() }));
vi.mock("electron", () => ({
  contextBridge: { exposeInMainWorld },
  ipcRenderer: { send, invoke: vi.fn() },
  webUtils: {},
}));

it("sends one dedicated new-window message without a renderer-supplied menu id", async () => {
  await import("../src/preload/index");
  expect(exposeInMainWorld).toHaveBeenCalledOnce();
  const [name, bridge] = exposeInMainWorld.mock.calls[0] as [string, AkraBridge];
  expect(name).toBe("akra");
  bridge.newWindow();
  expect(send).toHaveBeenCalledExactlyOnceWith(IPC_CHANNELS.newWindow);
  bridge.newWindow();
  expect(send).toHaveBeenCalledTimes(2);
  expect(send.mock.calls).toEqual([[IPC_CHANNELS.newWindow], [IPC_CHANNELS.newWindow]]);
});
