import { execFile } from "node:child_process";
import { readFile } from "node:fs/promises";
import { homedir } from "node:os";
import { isAbsolute, join, relative, resolve } from "node:path";
import { promisify } from "node:util";
import { resolveTunnelClientState, TunnelRuntimeService } from "akra-tunnel-core/tunnel";

import type { TunnelConnectionEvidence } from "../shared/tunnelMonitor";

export type TunnelInstall = "ready" | "missing" | "invalid";
export type TunnelConnection = "connected" | "offline" | "unknown";

export async function delegatedTunnelStatus(home: string, runtimeHome = home): Promise<{ install: TunnelInstall; connection: TunnelConnection }> {
  const { install, connection } = await delegatedTunnelObservation(home, runtimeHome);
  return { install, connection };
}

/** The status plus the evidence line the Tunnel panel shows. */
export async function delegatedTunnelObservation(home: string, runtimeHome = home): Promise<{ install: TunnelInstall } & TunnelConnectionEvidence> {
  const runtime = join(runtimeHome, "runtime", "cokacremote");
  const integrity = new TunnelRuntimeService({
    manifestPath: join(runtime, ".akra-runtime.json"),
    verifyInstalledCore: true,
    artifacts: { entrySha256: join(runtime, "dist", "src", "stdio-server.js") },
  });
  const [{ state }, evidence] = await Promise.all([integrity.getStatus(), tunnelConnectionEvidence(home, undefined, undefined, runtimeHome)]);
  return { install: state, ...evidence };
}

const execute = promisify(execFile);

async function clientJson(binary: string, args: string[], stateDirectory?: string) {
  const { stdout } = await execute(binary, args, {
    windowsHide: true, timeout: 1_200, maxBuffer: 256_000, encoding: "utf8",
    ...(stateDirectory && { env: { ...process.env, TUNNEL_CLIENT_STATE_DIR: stateDirectory } }),
  });
  return JSON.parse(stdout);
}

/** tunnel-client keeps its health URL files under its own XDG-style state root, also on Windows. */
export function tunnelClientStateRoot(env = process.env, home = homedir()): string {
  return join(env.XDG_STATE_HOME?.trim() || join(home, ".local", "state"), "tunnel-client");
}

function isInside(root: string, path: string): boolean {
  const child = relative(root, resolve(path));
  return Boolean(child) && !child.startsWith("..") && !isAbsolute(child);
}

/** The launcher uses these two read-only tunnel-client commands for its status. */
export async function tunnelConnection(home: string, run = clientJson, stateRoot?: string): Promise<TunnelConnection> {
  return (await tunnelConnectionEvidence(home, run, stateRoot)).connection;
}

type ConfigAlias = { alias: string } | { reason: "config_missing" | "config_invalid" | "failed" };

async function configAlias(home: string): Promise<ConfigAlias> {
  let content: string;
  try { content = await readFile(join(home, "config.json"), "utf8"); } catch (error) {
    return { reason: (error as NodeJS.ErrnoException).code === "ENOENT" ? "config_missing" : "failed" };
  }
  try {
    const { alias } = JSON.parse(content) ?? {};
    return typeof alias === "string" && /^[a-z0-9][a-z0-9._-]{0,127}$/i.test(alias)
      ? { alias } : { reason: "config_invalid" };
  } catch {
    return { reason: "config_invalid" };
  }
}

/** Only a real nonzero runtime-status exit may prove the runtime is absent. */
function runtimeAbsent(error: unknown): boolean {
  if (!error || typeof error !== "object") return false;
  const failure = error as { code?: unknown; killed?: unknown; signal?: unknown; stdout?: unknown; stderr?: unknown };
  if (typeof failure.code !== "number" || !Number.isInteger(failure.code) || failure.code === 0
    || failure.killed || failure.signal) return false;
  const output = [failure.stdout, failure.stderr].filter((value): value is string => typeof value === "string").join("\n").slice(0, 256_000);
  return /unknown alias|alias[^\r\n]{0,160}is not known|(?:managed )?runtime[^\r\n]{0,160}(?:not found|not running)|^(?:error:\s*)?(?:not found|not running)\s*$/im.test(output);
}

export async function tunnelConnectionEvidence(home: string, run = clientJson, stateRoot?: string, runtimeHome = home): Promise<TunnelConnectionEvidence> {
  const failed = { connection: "unknown", reason: "failed" } as const;
  const config = await configAlias(home);
  if ("reason" in config) return { connection: "unknown", reason: config.reason };
  try {
    const binary = join(runtimeHome, "bin", process.platform === "win32" ? "tunnel-client.exe" : "tunnel-client");
    const { directory } = resolveTunnelClientState(home);
    const healthRoot = stateRoot ?? directory ?? tunnelClientStateRoot();
    let status;
    try { status = await run(binary, ["runtimes", "status", config.alias, "--json"], directory); } catch (error) {
      return runtimeAbsent(error) ? { connection: "offline", reason: "runtime_stopped" } : failed;
    }
    const running = status?.process_running ?? status?.running;
    if (running === false) return { connection: "offline", reason: "runtime_stopped" };
    if (running === true && (status?.healthy === false || status?.ready === false)) {
      return { connection: "offline", reason: "runtime_unready" };
    }
    if (running !== true || status?.healthy !== true || status?.ready !== true) return failed;
    const urlFile = status.health_url_file ?? status.process?.health?.url_file ?? status.process?.health_url_file;
    const pid = status.process?.pid;
    if (typeof urlFile !== "string" || !isAbsolute(urlFile) || !Number.isSafeInteger(pid) || pid <= 0) return failed;
    if (![home, healthRoot].some((root) => isInside(root, urlFile))) return failed;
    const health = await run(binary, ["health", "--url-file", urlFile, "--require-control-plane-poll", "--pid", String(pid), "--json"], directory);
    const poll = health?.control_plane_poll;
    if (poll?.ok !== true || typeof poll.value !== "number" || !Number.isFinite(poll.value)) return failed;
    const lastControlPollAt = Math.round(poll.value * 1_000);
    const age = Date.now() - lastControlPollAt;
    if (age >= 0 && age <= 90_000) {
      return { connection: "connected", pollAgeSeconds: Math.round(age / 1_000), lastControlPollAt };
    }
    return age > 90_000 ? { connection: "offline", reason: "stale", lastControlPollAt } : failed;
  } catch {
    return failed;
  }
}
