import { EventEmitter } from "node:events";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { fork } = vi.hoisted(() => ({ fork: vi.fn() }));
vi.mock("electron", () => ({ utilityProcess: { fork } }));

import { startDelegatedChatProcess } from "../src/main/delegatedChatProcess";

class Child extends EventEmitter {
  postMessage = vi.fn();
  kill = vi.fn(() => true);
}
beforeEach(() => fork.mockReset());

describe("delegated chat Gateway launch binding", () => {
  it("uses the captured Gateway environment/cwd and sends its matching endpoint after child spawn", async () => {
    const child = new Child();
    fork.mockReturnValue(child);
    const launch = Object.freeze({
      endpoint: "\\\\.\\pipe\\akra-gateway-S-1-5-18-" + "b".repeat(64),
      env: Object.freeze({ AKRA_HOME: "C:/profiles/one", PATH: "C:/fixed/bin" }),
      cwd: "C:/launch",
    });
    const close = startDelegatedChatProcess("/app/worker.js", launch, vi.fn());
    expect(fork).toHaveBeenCalledWith("/app/worker.js", [], {
      serviceName: "Akra Delegated Chat Gateway", env: launch.env, cwd: launch.cwd,
    });
    expect(child.postMessage).not.toHaveBeenCalled();
    child.emit("spawn");
    expect(child.postMessage).toHaveBeenCalledWith({ type: "start", endpoint: launch.endpoint });
    const closed = close();
    child.emit("exit");
    await closed;
    expect(child.postMessage).toHaveBeenLastCalledWith({ type: "dispose" });
  });

  it("does not start the reverse connection if disposal wins the spawn race", async () => {
    const child = new Child();
    fork.mockReturnValue(child);
    const close = startDelegatedChatProcess("/app/worker.js", { endpoint: "/private/gateway", env: {}, cwd: "/launch" }, vi.fn());
    const closed = close();
    child.emit("spawn");
    child.emit("exit");
    await closed;
    expect(child.postMessage.mock.calls).toEqual([[{ type: "dispose" }]]);
  });
});
