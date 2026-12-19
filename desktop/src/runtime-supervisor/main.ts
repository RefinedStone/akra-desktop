import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync } from "node:fs";
import { isAbsolute, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import { app, powerMonitor } from "electron";

import { delegatedChatHome } from "../main/delegatedChatDriver";
import { delegatedChatEnvironmentAllowed } from "../main/delegatedChatController";
import { resolveAkraHome, resolveGatewayLaunchContext } from "../main/gatewayEndpoint";
import { ManagedTunnelBundle } from "../main/managedTunnelBundle";
import { parseTunnelControlRequest } from "../main/managedTunnelControl";
import type { WebRuntimeResponse } from "../main/webRuntimeClient";
import { CHAT_CONVERSATION } from "../shared/delegatedChat";
import { openTunnelUserService, type TunnelUserService } from "../tunnel-service/service";
import { WebHostProcess } from "./webHostProcess";

async function run(): Promise<void> {
  const dataArgument = "--akra-runtime-desktop-data=";
  const desktopData = process.argv.find(arg => arg.startsWith(dataArgument))?.slice(dataArgument.length)
    ?? process.env.AKRA_WEB_RUNTIME_DESKTOP_DATA;
  if (!desktopData || !isAbsolute(desktopData)) throw new Error("Runtime requires local Desktop data");
  const browserAllowed = delegatedChatEnvironmentAllowed({
    blueprint: false, hidden: false, rendererUrl: process.env.ELECTRON_RENDERER_URL,
    debugging: app.commandLine.hasSwitch("remote-debugging-port") || app.commandLine.hasSwitch("remote-debugging-pipe"),
    argv: process.argv, execArgv: process.execArgv, nodeOptions: process.env.NODE_OPTIONS,
  });

  const endpoint = process.env.AKRA_GATEWAY_ENDPOINT ?? resolveAkraHome(process.platform, process.env);
  const scope = createHash("sha256").update(endpoint).digest("hex");
  const shellData = join(desktopData, "runtime-supervisor", scope);
  mkdirSync(shellData, { recursive: true, mode: 0o700 });
  app.setPath("userData", shellData);
  app.disableHardwareAcceleration();
  if (!app.requestSingleInstanceLock()) {
    app.exit(0);
    return;
  }

  const gateway = await resolveGatewayLaunchContext(process.cwd(), {
    ...(app.isPackaged && { resourcesDir: process.resourcesPath }),
  });
  const receipt = app.isPackaged ? join(process.resourcesPath, "tunnel-runtime.json")
    : process.env.AKRA_DESKTOP_TUNNEL_RECEIPT?.trim();
  const runtimeStore = join(desktopData, "tunnel-runtimes");
  const bundle = receipt ? new ManagedTunnelBundle(resolve(receipt), runtimeStore) : undefined;
  const web = new WebHostProcess({
    gateway, desktopData, executable: process.execPath, appArgs: app.isPackaged ? [] : [app.getAppPath()],
  });
  let tunnel: TunnelUserService | undefined;
  let initializing: Promise<TunnelUserService | undefined> | undefined;
  let webOperations: Promise<unknown> = Promise.resolve();
  const cancelledIntents = new Set<string>();
  let quitting = false;

  function openTunnel(): Promise<TunnelUserService | undefined> {
    if (tunnel) return Promise.resolve(tunnel);
    if (initializing) return initializing;
    initializing = (async () => {
      const installed = await bundle?.installed().catch(() => undefined);
      if (!receipt || installed?.desktopManagedOwnershipVersion !== 1 || quitting) return undefined;
      const opened = await openTunnelUserService({
        location: "managed", home: delegatedChatHome(), receipt: resolve(receipt), runtimeStore,
      }, powerMonitor);
      if (opened.watching) tunnel = opened;
      return opened;
    })().finally(() => { initializing = undefined; });
    return initializing;
  }

  function runWeb<T>(operation: () => Promise<T>): Promise<T> {
    const started = webOperations.then(operation);
    webOperations = started.catch(() => {});
    return started;
  }

  async function execute(value: unknown): Promise<WebRuntimeResponse> {
    if (!value || typeof value !== "object") return { status: "failed" };
    const { operation, conversationUrl, request, intent } = value as Record<string, unknown>;
    const intentId = typeof intent === "string" && intent.length === 36 ? intent : undefined;
    if (operation === "status") {
      const browser = await web.request("status").catch(() => undefined);
      return {
        status: "ok", protocolVersion: 1, supervisorPid: process.pid, webHostPid: web.pid ?? null,
        webRegistered: browser?.registered === true, webManual: browser?.manual === true, watchingTunnel: !!tunnel,
      };
    }
    if (quitting) return { status: "busy" };
    if (operation === "tunnelStatus") {
      return (await (await openTunnel())?.status()) ?? { status: "unavailable" };
    }
    if (operation === "tunnelControl") {
      const parsed = parseTunnelControlRequest(request);
      if (!parsed) return { status: "failed" };
      return (await (await openTunnel())?.control(parsed)) ?? { status: "unavailable" };
    }
    if (operation === "startWeb") {
      if (!browserAllowed) return { status: "unavailable" };
      return runWeb(async () => {
        const cancelled = () => quitting || (intentId !== undefined && cancelledIntents.has(intentId));
        if (cancelled()) return { status: "unavailable" };
        const alreadyRunning = web.pid !== undefined;
        await web.start();
        const deadline = Date.now() + 8_000;
        while (!cancelled() && Date.now() < deadline) {
          const state = await web.request("status");
          if (state.registered === true) return { status: "ok" };
          if (state.status === "unavailable") break;
          await delay(150);
        }
        if (!alreadyRunning) await web.stop();
        return { status: "unavailable" };
      });
    }
    if (operation === "stopWeb") {
      if (intentId) {
        if (cancelledIntents.size >= 128) cancelledIntents.delete(cancelledIntents.values().next().value!);
        cancelledIntents.add(intentId);
      }
      await runWeb(() => web.stop());
      return { status: "ok" };
    }
    if (operation === "webAccount") return web.request("account");
    if (operation === "webManual" && (conversationUrl === undefined
      || (typeof conversationUrl === "string" && CHAT_CONVERSATION.test(conversationUrl)))) {
      return web.request("manual", conversationUrl);
    }
    return { status: "failed" };
  }

  await app.whenReady();
  app.dock?.hide();
  app.on("window-all-closed", () => {});
  const bridge = spawn(gateway.executable, ["desktop-runtime-bridge"], {
    cwd: gateway.cwd, env: gateway.env, windowsHide: true, stdio: ["pipe", "pipe", "ignore"],
  });
  bridge.stdin.on("error", () => {});
  const input = createInterface({ input: bridge.stdout, crlfDelay: Infinity });
  bridge.on("error", () => input.close());
  const frames = input[Symbol.asyncIterator]();
  const ready = await frames.next();
  if (ready.done || JSON.parse(ready.value).protocolVersion !== 1) {
    bridge.stdin.end();
    app.exit(1);
    return;
  }
  void openTunnel().catch(() => {});
  const pending = new Set<Promise<unknown>>();
  const reply = (id: number, response: WebRuntimeResponse) =>
    new Promise<void>((accept, reject) => bridge.stdin.write(JSON.stringify({ id, response }) + "\n",
      error => error ? reject(error) : accept()));
  let normalExit = false;
  try {
    for await (const line of { [Symbol.asyncIterator]: () => frames }) {
      const { id, request } = JSON.parse(line) as { id: number; request?: { operation?: string } };
      if (!Number.isSafeInteger(id) || id <= 0) continue;
      if (request?.operation === "shutdown" && !quitting) {
        quitting = true;
        await Promise.allSettled(pending);
        await initializing?.catch(() => undefined);
        try {
          const state = await tunnel?.status();
          if (state?.status === "ok" && state.owner === "akra") {
            if ((await tunnel?.control({ operation: "stop" }))?.status !== "ok") throw new Error("Tunnel stop failed");
          }
          await web.stop();
          await tunnel?.close();
          await reply(id, { status: "ok" });
          normalExit = true;
          break;
        } catch {
          quitting = false;
          await reply(id, { status: "failed" });
        }
        continue;
      }
      const operation = execute(request).catch(() => ({ status: "failed" })).then(response => reply(id, response));
      pending.add(operation);
      void operation.catch(() => {}).finally(() => pending.delete(operation));
    }
  } finally {
    bridge.stdin.end();
    if (!normalExit) {
      await Promise.allSettled([web.stop(), tunnel?.close()]);
    }
    app.exit(normalExit ? 0 : 1);
  }
}

void run().catch(() => app.exit(1));
