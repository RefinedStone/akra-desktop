// StrictMode 는 개발 실행에서 앱을 붙이고, 떼고, 다시 붙인다. main 의 접속 관리와 renderer 의 세션을 IPC 줄로 잇는다.
import { expect, it } from "vitest";

import type { GatewayConnectionOptions } from "../src/main/gatewayConnection";
import { GatewayWindowSession } from "../src/main/gatewayWindowSession";
import type { SessionBridge } from "../src/renderer/session/desktopSession";
import { DesktopSession } from "../src/renderer/session/desktopSession";
import { desktopSessionStore, useDesktopStore } from "../src/renderer/session/desktopStore";
import type { ConnectionState } from "../src/shared/bridge";

const settle = () => new Promise((done) => setTimeout(done, 0));

it("initializes one connection once when the app mounts twice", async () => {
  const initialized: number[] = [];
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
      const connection = opened.push(options);
      return {
        // 앱이 붙는 동안 소켓이 열린다. 붙는 일이 길어 renderer 는 그 알림을 나중에 읽는다.
        start: () => options.onState({ phase: "connected", endpoint: "fixture" }),
        close: () => undefined,
        send: (text) => {
          if ((JSON.parse(text) as { method?: string }).method === "initialize") initialized.push(connection);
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
  for (const deliver of toRenderer.splice(0)) deliver();
  await settle();

  expect(initialized).toEqual([opened.length]);
  session.stop();
});
