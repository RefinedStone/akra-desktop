import { execFile, spawn } from "node:child_process";
import { setTimeout as delay } from "node:timers/promises";
import type { GatewayLaunchContext } from "./gatewayEndpoint";

const BRIDGE_TIMEOUT_MS = 315_000;
const PROBE_TIMEOUT_MS = 2_000;
const LAUNCH_TIMEOUT_MS = 12_000;
const FRAME_LIMIT_BYTES = 64 * 1024;

export type WebRuntimeResponse = { status: string; [key: string]: unknown };

export interface WebRuntimeLaunch {
  gateway: GatewayLaunchContext;
  executable: string;
  appArgs: string[];
  desktopData: string;
  tunnelReceipt?: string;
}

/** A request child is disposable. Disconnecting it never closes the runtime owner. */
export function requestWebRuntime(
  context: GatewayLaunchContext, request: object, timeout = BRIDGE_TIMEOUT_MS,
): Promise<WebRuntimeResponse> {
  return new Promise((resolve, reject) => {
    const input = JSON.stringify(request) + "\n";
    if (Buffer.byteLength(input) >= FRAME_LIMIT_BYTES) {
      reject(new Error("Runtime request is too large"));
      return;
    }
    const child = execFile(context.executable, ["desktop-runtime-call"], {
      cwd: context.cwd, env: context.env, windowsHide: true, maxBuffer: FRAME_LIMIT_BYTES, timeout,
    }, (error, stdout) => {
      if (error) {
        reject(new Error("Runtime supervisor is unavailable"));
        return;
      }
      try {
        const result = JSON.parse(stdout) as WebRuntimeResponse;
        if (typeof result?.status !== "string") throw new Error("Invalid runtime response");
        resolve(result);
      } catch {
        reject(new Error("Invalid runtime response"));
      }
    });
    child.stdin?.on("error", () => {});
    child.stdin?.end(input);
  });
}

export async function connectWebRuntime(options: WebRuntimeLaunch): Promise<WebRuntimeResponse> {
  const { gateway, executable, appArgs, desktopData, tunnelReceipt } = options;
  const probe = () => requestWebRuntime(gateway, { operation: "status" }, PROBE_TIMEOUT_MS).catch(() => undefined);
  const running = await probe();
  if (running) {
    if (running.protocolVersion !== 1) throw new Error("Unsupported runtime protocol");
    return running;
  }

  // Competing launchers may start candidates. The native endpoint grants ownership before
  // a candidate can touch the browser journal, the Tunnel worker, or the recovery timer.
  const child = spawn(executable, [...appArgs, "--akra-runtime-supervisor"], {
    cwd: gateway.cwd, windowsHide: true, detached: true, stdio: "ignore",
    env: {
      ...gateway.env,
      AKRA_GATEWAY_BIN: gateway.executable,
      AKRA_GATEWAY_ENDPOINT: gateway.endpoint,
      AKRA_WEB_RUNTIME_DESKTOP_DATA: desktopData,
      ...(tunnelReceipt && { AKRA_DESKTOP_TUNNEL_RECEIPT: tunnelReceipt }),
    },
  });
  child.on("error", () => {});
  child.unref();

  const deadline = Date.now() + LAUNCH_TIMEOUT_MS;
  while (Date.now() < deadline) {
    await delay(100);
    const status = await probe();
    if (status) {
      if (status.protocolVersion !== 1) throw new Error("Unsupported runtime protocol");
      return status;
    }
  }
  throw new Error("Runtime supervisor did not become available");
}
