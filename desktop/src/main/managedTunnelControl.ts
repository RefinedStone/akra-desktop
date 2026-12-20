import { fork, type ChildProcess } from "node:child_process";
import { readFile, rm, writeFile } from "node:fs/promises";
import { resolveTunnelClientState } from "akra-tunnel-core/tunnel";
import type { TunnelControlRequest, TunnelControlResult, TunnelManagementStatus } from "../shared/tunnelMonitor";
import type { InstalledBundle } from "./managedTunnelBundle";

const recoveryIntervalMs = 30_000;
// The service waits up to two minutes each for client startup and readiness.
const operationTimeoutMs = 300_000;
type Request = TunnelControlRequest | { operation: "recover" | "status" };
type Reply = { id: number; ok: boolean; configured?: boolean; error?: string; owner?: unknown; running?: unknown; ready?: unknown };
type WorkerResult = TunnelControlResult & { owner?: unknown; running?: unknown; ready?: unknown };
type RuntimeProfile = { home: string; stateDirectory: string | undefined; recoveryBinding: string };
const isolatedEnv = new Set(["NODE_OPTIONS", "ELECTRON_RUN_AS_NODE", "AKRA_TUNNEL_RUNTIME_KEY",
  "TUNNEL_CLIENT_STATE_DIR", "AKRA_TUNNEL_HOME", "AKRA_TUNNEL_RUNTIME_HOME", "AKRA_TUNNEL_PROJECT_ROOT", "AKRA_TUNNEL_NODE_BIN"]);

function runtimeProfile(home: string): RuntimeProfile {
  const state = resolveTunnelClientState(home);
  return {
    home,
    stateDirectory: state.directory,
    recoveryBinding: state.directory === undefined ? home : JSON.stringify([home, state.directory]),
  };
}

export function parseTunnelControlRequest(value: unknown): TunnelControlRequest | null {
  if (!value || typeof value !== "object") return null;
  const { operation, tunnelId, runtimeApiKey } = value as Record<string, unknown>;
  if (operation === "configuration" || operation === "start" || operation === "stop") return { operation };
  if (operation === "configure" && typeof tunnelId === "string" && typeof runtimeApiKey === "string"
    && tunnelId.length > 0 && tunnelId.length <= 128 && runtimeApiKey.length > 0 && runtimeApiKey.length <= 4096) {
    return { operation, tunnelId, runtimeApiKey };
  }
  return null;
}

export class ManagedTunnelControl {
  private worker: { child: ChildProcess; entry: string; home: string; stateDirectory: string | undefined } | undefined;
  private pending = new Map<number, (result: WorkerResult) => void>();
  private operations: Promise<unknown> = Promise.resolve();
  private sequence = 0;
  private timer: NodeJS.Timeout | undefined;
  private holds = new Set<string>();
  private pendingStops = 0;
  private recovering = false;
  private recoverAfterCurrent = false;
  private disposed = false;

  constructor(
    private readonly installed: () => Promise<InstalledBundle | undefined>,
    private readonly home: () => string,
    // The standalone worker uses the bundle's durable ownership record.
    private readonly recoveryPreference: string | null,
    private readonly isScreenLocked: () => boolean = () => false,
  ) {}

  async control(request: TunnelControlRequest): Promise<TunnelControlResult> {
    if (this.disposed) return { status: "unavailable" };
    let profile: RuntimeProfile;
    try {
      profile = runtimeProfile(this.home());
    } catch {
      return { status: "failed" };
    }

    if (request.operation !== "stop") return this.enqueue(() => this.applyControl(request, profile));

    // A stop can arrive while recovery is waiting for the installed runtime.
    this.pendingStops += 1;
    return this.enqueue(() => this.applyControl(request, profile)).finally(() => { this.pendingStops -= 1; });
  }

  async status(): Promise<TunnelManagementStatus> {
    if (this.recoveryPreference !== null) return { status: "unavailable" };
    try {
      const result = await this.enqueue(() => this.send({ operation: "status" }, runtimeProfile(this.home())));
      if (result.status !== "ok") return result;
      const { owner, running, ready } = result;
      if ((owner === "akra" || owner === "external" || owner === "available" || owner === "unknown")
        && typeof running === "boolean" && typeof ready === "boolean") {
        return { status: "ok", owner, running, ready };
      }
    } catch { /* The profile could not be resolved. */ }
    return { status: "failed" };
  }

  private recoveryBlocked(): boolean {
    return this.pendingStops > 0 || this.holds.size > 0 || this.isScreenLocked();
  }

  private enqueue<T>(operation: () => Promise<T>): Promise<T> {
    const queued = this.operations.then(operation);
    this.operations = queued.catch(() => {});
    return queued;
  }

  private async applyControl(request: TunnelControlRequest, profile: RuntimeProfile): Promise<TunnelControlResult> {
    try {
      if (request.operation === "stop" && this.recoveryPreference !== null) {
        const preference = await readFile(this.recoveryPreference, "utf8").catch((error: NodeJS.ErrnoException) => {
          if (error.code === "ENOENT") return null;
          throw error;
        });
        // Cancel this profile's recovery before the worker can lose the stop reply.
        if (preference === profile.recoveryBinding) await rm(this.recoveryPreference, { force: true });
      }
      const result = await this.send(request, profile);
      if (request.operation === "start" && result.status === "ok" && this.recoveryPreference !== null) {
        await writeFile(this.recoveryPreference, profile.recoveryBinding, { mode: 0o600 });
      }
      return result;
    } catch {
      return { status: "failed" };
    }
  }

  watch() {
    if (this.disposed || this.timer) return;
    this.timer = setInterval(() => void this.recover(), recoveryIntervalMs);
    if (this.recoveryPreference !== null) this.timer.unref();
    void this.recover();
  }

  setPowerHold(reason: "locked" | "suspended", active: boolean) {
    if (active) {
      this.holds.add(reason);
      return;
    }
    const wasHeld = this.holds.delete(reason);
    if (this.holds.size || (!wasHeld && this.recoveryPreference === null)) return;
    if (this.recovering) this.recoverAfterCurrent = true;
    else void this.recover();
  }

  private async recover(): Promise<void> {
    if (this.disposed || this.holds.size || this.recovering) return;
    this.recovering = true;
    try {
      await this.enqueue(async () => {
        if (this.recoveryBlocked()) return;
        const profile = runtimeProfile(this.home());
        if (this.recoveryPreference !== null
          && await readFile(this.recoveryPreference, "utf8").catch(() => null) !== profile.recoveryBinding) return;
        await this.send({ operation: "recover" }, profile);
      });
    } catch {
      // An unreadable profile cannot trigger automatic recovery.
    } finally {
      this.recovering = false;
      if (this.recoverAfterCurrent) {
        this.recoverAfterCurrent = false;
        void this.recover();
      }
    }
  }

  private async send(request: Request, profile: RuntimeProfile): Promise<WorkerResult> {
    if (this.disposed) return { status: "unavailable" };
    try {
      const bundle = await this.installed();
      if (this.disposed || bundle?.desktopControlVersion !== 1
        || (this.recoveryPreference === null && bundle.desktopManagedOwnershipVersion !== 1)) return { status: "unavailable" };
      if (request.operation === "recover") {
        if (this.recoveryBlocked()) return { status: "busy" };
        const selected = runtimeProfile(this.home());
        if (selected.recoveryBinding !== profile.recoveryBinding || selected.stateDirectory !== profile.stateDirectory) {
          return { status: "busy" };
        }
        // A recovery sent after the wake already covers that wake.
        this.recoverAfterCurrent = false;
      }
      const child = this.connection(bundle, profile);
      const id = ++this.sequence;
      return await new Promise(resolve => {
        const timeout = setTimeout(() => this.disconnect(), operationTimeoutMs);
        this.pending.set(id, result => {
          clearTimeout(timeout);
          this.pending.delete(id);
          resolve(result);
        });
        try {
          child.send({ id, ...request }, error => { if (error) this.pending.get(id)?.({ status: "failed" }); });
        } catch {
          this.pending.get(id)?.({ status: "failed" });
        }
      });
    } catch {
      return { status: "failed" };
    }
  }

  private connection(bundle: InstalledBundle, { home, stateDirectory }: RuntimeProfile): ChildProcess {
    const current = this.worker;
    if (current?.entry === bundle.cli && current.home === home && current.stateDirectory === stateDirectory
      && current.child.connected) return current.child;
    this.disconnect();
    const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !isolatedEnv.has(name.toUpperCase())));
    const child = fork(bundle.cli, [this.recoveryPreference === null ? "desktop-managed-control" : "desktop-control"], {
      cwd: bundle.manager, execPath: bundle.node, execArgv: [], windowsHide: true,
      env: { ...env, AKRA_TUNNEL_HOME: home, AKRA_TUNNEL_RUNTIME_HOME: bundle.artifactHome,
        AKRA_TUNNEL_PROJECT_ROOT: bundle.manager, AKRA_TUNNEL_NODE_BIN: bundle.node,
        ...(stateDirectory && { TUNNEL_CLIENT_STATE_DIR: stateDirectory }),
        ...(bundle.shell && { AKRA_TUNNEL_SHELL: bundle.shell }) },
      stdio: ["ignore", "ignore", "ignore", "ipc"],
    });
    this.worker = { child, entry: bundle.cli, home, stateDirectory };
    child.on("message", (message: unknown) => {
      if (this.worker?.child !== child || !message || typeof message !== "object") return;
      const { id, ok, error, configured, owner, running, ready } = message as Reply;
      if (typeof id !== "number" || typeof ok !== "boolean") return;
      this.pending.get(id)?.(ok ? {
        status: "ok",
        ...(typeof configured === "boolean" && { configured }),
        ...(owner !== undefined && { owner, running, ready }),
      } : { status: error === "busy" || error === "external" ? error : "failed" });
    });
    const closed = () => { if (this.worker?.child === child) this.disconnect(); };
    child.on("error", closed);
    child.once("disconnect", closed);
    child.once("exit", closed);
    return child;
  }

  private disconnect() {
    const worker = this.worker;
    this.worker = undefined;
    for (const resolve of this.pending.values()) resolve({ status: "failed" });
    if (worker?.child.connected) worker.child.disconnect();
  }

  dispose() {
    this.disposed = true;
    clearInterval(this.timer);
    this.disconnect();
  }
}
