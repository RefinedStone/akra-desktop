import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { describe, expect, it, vi } from "vitest";
import { WebSocketServer } from "ws";

import { requestGatewayStop, restartGateway } from "../src/main/gatewayRestart";

const pipe = (name: string) => process.platform === "win32" ? `\\\\.\\pipe\\${name}` : join(tmpdir(), `${name}.sock`);

/** 끄기 요청 하나에 답하는 Gateway 이다. */
async function gateway(answer: (path: string | undefined, text: string) => string | null) {
  const endpoint = pipe(`akra-restart-${process.pid}-${Math.random().toString(36).slice(2)}`);
  const server = createServer(), sockets = new WebSocketServer({ server });
  sockets.on("connection", (socket, request) => socket.on("message", (data) => {
    const said = answer(request.url, data.toString());
    if (said === null) socket.close(); else socket.send(said);
  }));
  await new Promise<void>((done) => server.listen(endpoint, done));
  return { endpoint, close: () => new Promise((done) => { sockets.close(); server.close(done); }) };
}

describe("Gateway restart", () => {
  it("asks the Gateway to stop with the exact request, and takes its answer", async () => {
    for (const stopped of [true, false]) {
      const asked = vi.fn();
      const { endpoint, close } = await gateway((path, text) => { asked(path, text); return JSON.stringify({ jsonrpc: "2.0", id: 1, result: { stopped } }); });
      expect(await requestGatewayStop(endpoint)).toBe(stopped);
      // `crates/platform/src/gateway_endpoint.rs` 와 글자까지 같아야 한다.
      expect(asked).toHaveBeenCalledExactlyOnceWith("/host/akra-lifecycle", '{"jsonrpc":"2.0","id":1,"method":"akra/gateway/stop","params":{}}');
      await close();
    }
  });

  it("does not take a lost or unknown answer for a stop, but a Gateway that is not there is stopped", async () => {
    for (const said of [null, '{"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"no"}}']) {
      const { endpoint, close } = await gateway(() => said);
      await expect(requestGatewayStop(endpoint)).rejects.toThrow("확인하지 못했습니다");
      await close();
    }
    expect(await requestGatewayStop(pipe("akra-restart-nobody-" + process.pid))).toBe(true);
  });

  it("always attaches again, and asks again while the Gateway still sees the closed clients", async () => {
    const log: string[] = [];
    const session = { pause: () => { log.push("pause"); return () => log.push("resume"); } };
    const answers = (...given: (boolean | Error)[]) => async () => { log.push("stop"); const next = given.shift()!; if (next instanceof Error) throw next; return next; };
    expect(await restartGateway("e", [session, session], answers(false, true), 0)).toBe("restarted");
    expect(log.splice(0)).toEqual(["pause", "pause", "stop", "stop", "resume", "resume"]);
    expect(await restartGateway("e", [session], async () => false, 0)).toBe("busy");
    expect(log.splice(0)).toEqual(["pause", "resume"]);
    await expect(restartGateway("e", [session], answers(new Error("lost")), 0)).rejects.toThrow("lost");
    expect(log.splice(0)).toEqual(["pause", "stop", "resume"]);
  });
});
