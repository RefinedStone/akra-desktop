import { mkdirSync } from "node:fs";
import { isAbsolute, join, resolve } from "node:path";
import { app, powerMonitor } from "electron";

import { connectDelegatedChat } from "../delegation/gateway";
import { delegatedChatEnvironmentAllowed } from "../main/delegatedChatController";
import { delegatedChatHome } from "../main/delegatedChatDriver";
import { DelegatedChatWindow } from "../main/delegatedChatWindow";
import { createDelegatedWebDriver } from "../main/delegatedWebDriver";
import { delegatedTunnelStatus } from "../main/delegatedTunnelStatus";
import { resolveGatewayLaunchContext, webHostGatewayOptions } from "../main/gatewayEndpoint";
import { ManagedTunnelBundle } from "../main/managedTunnelBundle";
import { keepCredentialIdentity } from "../main/userDataMigration";
import { CHAT_CONVERSATION } from "../shared/delegatedChat";
import { webHostId } from "./webHostId";

function send(message: object): Promise<void> {
  return new Promise(resolve => {
    if (process.connected && process.send) process.send(message, () => resolve());
    else resolve();
  });
}

async function main(): Promise<void> {
  const requestedData = process.env.AKRA_WEB_HOST_DESKTOP_DATA?.trim();
  if (!process.connected || !requestedData || !isAbsolute(requestedData)) throw new Error("Expected a private Web Host launch");
  const desktopData = requestedData;
  if (!delegatedChatEnvironmentAllowed({
    blueprint: false, hidden: false, rendererUrl: process.env.ELECTRON_RENDERER_URL,
    debugging: app.commandLine.hasSwitch("remote-debugging-port") || app.commandLine.hasSwitch("remote-debugging-pipe"),
    argv: process.argv, execArgv: process.execArgv, nodeOptions: process.env.NODE_OPTIONS,
  })) throw new Error("Web Host is unavailable in this environment");

  // Chromium cookies stay in this process's own profile. The durable send journal stays with Desktop.
  const ownerData = join(desktopData, "web-host-owner");
  const browserData = join(desktopData, "web-host-browser");
  void keepCredentialIdentity(app);
  mkdirSync(ownerData, { recursive: true, mode: 0o700 });
  app.setPath("userData", ownerData);
  if (!app.requestSingleInstanceLock()) {
    await send({ status: "busy" });
    app.exit(0);
    return;
  }
  mkdirSync(browserData, { recursive: true, mode: 0o700 });
  app.setPath("sessionData", browserData);

  await app.whenReady();
  app.dock?.hide();
  app.on("window-all-closed", () => {});
  const launch = await resolveGatewayLaunchContext(process.cwd(), {
    ...(app.isPackaged && { resourcesDir: process.resourcesPath }),
  });
  const hasLocalEndpoint = process.platform === "win32"
    ? launch.endpoint.startsWith("\\\\.\\pipe\\") : isAbsolute(launch.endpoint);
  if (!hasLocalEndpoint) throw new Error("Expected a local Gateway endpoint");

  const window = new DelegatedChatWindow();
  window.watchPowerTransitions(powerMonitor);
  const home = delegatedChatHome();
  const receipt = app.isPackaged ? join(process.resourcesPath, "tunnel-runtime.json")
    : process.env.AKRA_DESKTOP_TUNNEL_RECEIPT?.trim();
  const bundle = receipt ? new ManagedTunnelBundle(resolve(receipt), join(desktopData, "tunnel-runtimes")) : undefined;
  let driver: ReturnType<typeof createDelegatedWebDriver> | undefined;
  let retired = Promise.resolve();
  let closing = false;
  const stopHostId = webHostId(join(ownerData, "web-host-id"));
  const connection = connectDelegatedChat(
    { ...await webHostGatewayOptions(launch), stopHostId },
    async (...args) => (await registeredDriver()).dispatch(...args),
  );

  async function registeredDriver() {
    const signal = connection.registrationSignal();
    await retired;
    if (closing || !signal || signal.aborted) throw new Error("Web Host registration is unavailable");
    if (!driver) {
      const owner = createDelegatedWebDriver({
        window, launch, desktopData, stopHostId,
        tunnelStatus: async () => delegatedTunnelStatus(home, (await bundle?.installed().catch(() => undefined))?.artifactHome),
      });
      driver = owner;
      signal.addEventListener("abort", () => {
        driver = undefined;
        // Close the page and fence pending input now. A new owner waits for the journal lease.
        retired = owner.close().catch(() => {
          closing = true;
          app.exit(1);
        });
      }, { once: true });
    }
    return driver;
  }
  async function shutdown(): Promise<void> {
    if (closing) return;
    closing = true;
    connection.close();
    await retired;
    app.quit();
  }
  process.once("SIGINT", () => void shutdown().catch(() => app.exit(1)));
  process.once("SIGTERM", () => void shutdown().catch(() => app.exit(1)));
  if (process.env.AKRA_WEB_HOST_RUNTIME_OWNER === "1") {
    process.once("disconnect", () => void shutdown().catch(() => app.exit(1)));
    if (!process.connected) {
      await shutdown();
      return;
    }
  }
  process.on("message", value => {
    if (closing || !value || typeof value !== "object") return;
    const { id, operation, conversationUrl } = value as Record<string, unknown>;
    if (typeof id !== "number" || !Number.isSafeInteger(id) || id <= 0) return;
    if (operation === "shutdown") {
      void shutdown().catch(() => app.exit(1));
      return;
    }
    void (async () => {
      if (operation === "status") {
        await send({ id, status: "ok", registered: connection.isRegistered(), manual: window.isManual });
        return;
      }
      if (operation === "account" && connection.isRegistered()) {
        const owner = await registeredDriver();
        const status = await owner.dispatch("status", "") as { tunnel?: { host?: boolean; readiness?: string } };
        if (owner !== driver) throw new Error("Web Host registration changed");
        await send({ id, status: "ok", owner: status.tunnel?.host === true, readiness: status.tunnel?.readiness ?? "unknown" });
        return;
      }
      if (operation !== "manual" || !connection.isRegistered()
        || (conversationUrl !== undefined && (typeof conversationUrl !== "string" || !CHAT_CONVERSATION.test(conversationUrl)))) {
        await send({ id, status: "unavailable" });
        return;
      }
      // A manual view must hold the same durable profile lease as an automated turn.
      const owner = await registeredDriver();
      const status = await owner.dispatch("status", "") as { tunnel?: { host?: boolean } };
      if (!status.tunnel?.host || closing || owner !== driver) {
        await send({ id, status: "busy" });
        return;
      }
      const opened = await window.openForManualUse(conversationUrl);
      await send({ id, status: opened ? "ok" : "document_preserved" });
    })().catch(() => send({ id, status: "failed" }));
  });
  await send({ status: "ready" });
}

void main().catch(() => app.exit(1));
