// StrictMode 는 개발 실행에서 앱을 붙이고, 떼고, 다시 붙인다. main 의 접속 관리와 renderer 의 세션을 IPC 줄로 잇는다.
import { expect, it } from "vitest";

import type { GatewayConnectionOptions } from "../src/main/gatewayConnection";
import { GatewayWindowSession } from "../src/main/gatewayWindowSession";
import type { SessionBridge } from "../src/renderer/session/desktopSession";
import { DesktopSession } from "../src/renderer/session/desktopSession";
import { desktopSessionStore, useDesktopStore } from "../src/renderer/session/desktopStore";
import type { ConnectionState } from "../src/shared/bridge";

const answers: Record<string, unknown> = {
  initialize: { codexHome: "/fixture" },
  "akra/gateway/info": { codexVersion: "0.0.0" },
  "thread/list": { data: [], nextCursor: null },
};

const settle = () => new Promise((done) => setTimeout(done, 0));

it("initializes one connection once when the app mounts twice", async () => {
  /** 접속마다 받은 method 이다. */
  const received: string[][] = [];
  const opened: GatewayConnectionOptions[] = [];
  const messages = new Set<(text: string) => void>();
  const states = new Set<(state: ConnectionState) => void>();
  /** main 이 보냈고 renderer 가 아직 읽지 않은 것이다. */
  const toRenderer: (() => void)[] = [];
  const main = new GatewayWindowSession({
    owner: 1,
    role: { kind: "main" },
    resolve: () => ({ endpoint: "fixture" }),
    connect: (options) => {
      opened.push(options);
      const methods: string[] = [];
      received.push(methods);
      return {
        // 앱이 붙는 동안 소켓이 열린다. 붙는 일이 길어 renderer 는 그 알림을 나중에 읽는다.
        start: () => options.onState({ phase: "connected", endpoint: "fixture" }),
        close: () => undefined,
        send: (text) => {
          const { id, method } = JSON.parse(text) as { id?: number; method: string };
          methods.push(method);
          const result = answers[method];
          if (id !== undefined) {
            options.onMessage(JSON.stringify(result ? { id, result } : { id, error: { code: -32601, message: "no such method" } }));
          }
          return true;
        },
      };
    },
    onMessage: (_host, text) => toRenderer.push(() => messages.forEach((listener) => listener(text))),
    onState: (_host, state) => toRenderer.push(() => states.forEach((listener) => listener(state))),
    onLocalState: () => undefined,
    closeRendererResources: () => undefined,
  });
  main.documentCommitted();
  const bridge: SessionBridge = {
    send: (text) => main.send(text),
    onMessage: (listener) => (messages.add(listener), () => messages.delete(listener)),
    onConnectionState: (listener) => (states.add(listener), () => states.delete(listener)),
    ready: () => main.ready(),
  };
  const mount = () => {
    const session = new DesktopSession(bridge, desktopSessionStore(useDesktopStore), "0.0.0-test");
    session.start();
    return session;
  };

  mount().stop();
  const session = mount();
  await settle();
  while (toRenderer.length > 0) {
    for (const deliver of toRenderer.splice(0)) deliver();
    await settle();
  }

  expect(opened).toHaveLength(1);
  const methods = received[0] ?? [];
  expect(methods.filter((method) => method === "initialize")).toHaveLength(1);
  expect(methods).toEqual(expect.arrayContaining(["initialized", "akra/gateway/info", "thread/list"]));
  expect(useDesktopStore.getState()).toMatchObject({ gateway: { codexVersion: "0.0.0" }, codexHome: "/fixture" });
  session.stop();
});
