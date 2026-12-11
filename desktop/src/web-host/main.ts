import { mkdirSync } from "node:fs";
import { isAbsolute, join, resolve } from "node:path";
import { app, powerMonitor } from "electron";

import { connectDelegatedChat } from "../delegation/gateway";
import { delegatedChatEnvironmentAllowed } from "../main/delegatedChatController";
import { delegatedChatHome } from "../main/delegatedChatDriver";
import { DelegatedChatWindow } from "../main/delegatedChatWindow";
import { createDelegatedWebDriver } from "../main/delegatedWebDriver";
import { delegatedTunnelStatus } from "../main/delegatedTunnelStatus";
import { resolveGatewayLaunchContext } from "../main/gatewayEndpoint";
import { ManagedTunnelBundle } from "../main/managedTunnelBundle";
import { keepCredentialIdentity } from "../main/userDataMigration";
import { CHAT_CONVERSATION } from "../shared/delegatedChat";

function send(message: object): Promise<void> {
  return new Promise(resolve => {
    if (process.connected && process.send) process.send(message, () => resolve());
    else resolve();
  });
}

async function main(): Promise<void> {
  const desktopData = process.env.AKRA_WEB_HOST_DESKTOP_DATA?.trim();
  if (!process.connected || !desktopData || !isAbsolute(desktopData)) throw new Error("Expected a private Web Host launch");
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
  const driver = createDelegatedWebDriver({
    window, launch, desktopData,
    tunnelStatus: async () => delegatedTunnelStatus(home, (await bundle?.installed().catch(() => undefined))?.artifactHome),
  });
  const connection = connectDelegatedChat({ endpoint: launch.endpoint, requireRegistration: true }, driver.dispatch.bind(driver));
  let closing = false;
  async function shutdown(): Promise<void> {
    if (closing) return;
    closing = true;
    const closed = driver.close();
    connection.close();
    await closed;
    app.quit();
  }
  process.once("SIGINT", () => void shutdown().catch(() => app.exit(1)));
  process.once("SIGTERM", () => void shutdown().catch(() => app.exit(1)));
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
        const status = await driver.dispatch("status", "") as { tunnel?: { host?: boolean; readiness?: string } };
        await send({ id, status: "ok", owner: status.tunnel?.host === true, readiness: status.tunnel?.readiness ?? "unknown" });
        return;
      }
      if (operation !== "manual" || !connection.isRegistered()
        || (conversationUrl !== undefined && (typeof conversationUrl !== "string" || !CHAT_CONVERSATION.test(conversationUrl)))) {
        await send({ id, status: "unavailable" });
        return;
      }
      // A manual view must hold the same durable profile lease as an automated turn.
      const status = await driver.dispatch("status", "") as { state: string; tunnel?: { host?: boolean } };
      if (!status.tunnel?.host || closing || !connection.isRegistered()) {
        await send({ id, status: "busy" });
        return;
      }
      await window.openForManualUse(conversationUrl);
      await send({ id, status: "ok" });
    })().catch(() => send({ id, status: "failed" }));
  });
  await send({ status: "ready" });
}

void main().catch(() => app.exit(1));
