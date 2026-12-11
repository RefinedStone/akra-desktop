import { app, powerMonitor } from "electron";
import { parseTunnelControlRequest } from "../main/managedTunnelControl";
import { openTunnelUserService, parseTunnelServiceSelection } from "./service";

async function run(): Promise<void> {
  if (!process.send || !process.connected) throw new Error("Tunnel service requires a private parent channel");
  // The first message comes from the launching local caller, through the inherited channel.
  const input = await new Promise<unknown>((resolve, reject) => {
    const disconnected = () => reject(new Error("Tunnel supervisor caller disconnected during setup"));
    process.once("disconnect", disconnected);
    process.once("message", value => {
      process.off("disconnect", disconnected);
      resolve(value);
    });
  });
  const selection = parseTunnelServiceSelection(input);
  if (!selection) throw new Error("Invalid Tunnel service profile");
  app.setName("Akra Tunnel Service");
  await app.whenReady();
  app.dock?.hide();

  const service = await openTunnelUserService(selection, powerMonitor);
  let closing = false;
  let started = false;
  const pending = new Set<Promise<void>>();
  async function close(): Promise<void> {
    await Promise.allSettled(pending);
    await service.close();
    app.exit(0);
  }
  const detached = async () => {
    await Promise.allSettled(pending);
    if (closing || started) return;
    const status = await service.status().catch(() => null);
    if (status?.status === "ok" && status.owner === "akra") return;
    closing = true;
    await close();
  };
  process.once("disconnect", () => void detached().catch(() => app.exit(1)));
  process.on("message", value => {
    if (closing || !value || typeof value !== "object") return;
    const { id, operation } = value as Record<string, unknown>;
    if (typeof id !== "number" || !Number.isSafeInteger(id) || id <= 0) return;
    if (operation === "shutdown") {
      closing = true;
      void close().catch(() => app.exit(1));
      return;
    }
    const request = parseTunnelControlRequest(value);
    const result = operation === "status" ? service.status() : request ? service.control(request)
      : Promise.resolve({ status: "failed" });
    const completion = result.catch(() => ({ status: "failed" })).then(result => {
      if (operation === "start" && result.status === "ok") started = true;
      if (operation === "stop" && result.status === "ok") started = false;
      if (process.connected) process.send?.({ id, ...result }, () => {});
    });
    pending.add(completion);
    void completion.finally(() => pending.delete(completion));
  });
  if (process.connected) process.send({ status: "ready" }, () => {});
  else await detached();
}

void run().catch(() => app.exit(1));
