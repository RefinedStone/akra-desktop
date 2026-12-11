import { spawn, type ChildProcess } from "node:child_process";
import { once } from "node:events";
import type { WebRuntimeLaunch, WebRuntimeResponse } from "../main/webRuntimeClient";

const DEADLINE_MS = 10_000;

/** The supervisor, rather than an individual Desktop client, owns the inherited channel. */
export class WebHostProcess {
  private nextId = 0;
  private child: ChildProcess | undefined;
  private starting: Promise<void> | undefined;
  private readonly pending = new Map<number, (value: WebRuntimeResponse) => void>();

  constructor(private readonly options: WebRuntimeLaunch) {}

  get pid(): number | undefined { return this.child?.pid; }

  start(): Promise<void> {
    if (this.starting) return this.starting;
    if (this.child) return Promise.resolve();
    const { gateway, executable, appArgs, desktopData } = this.options;
    const child = spawn(executable, [...appArgs, "--akra-web-host"], {
      cwd: gateway.cwd, windowsHide: true, stdio: ["ignore", "ignore", "ignore", "ipc"],
      env: { ...gateway.env, AKRA_WEB_HOST_DESKTOP_DATA: desktopData, AKRA_WEB_HOST_RUNTIME_OWNER: "1" },
    });
    this.child = child;
    const clear = () => {
      if (this.child !== child) return;
      this.child = undefined;
      for (const finish of this.pending.values()) finish({ status: "unavailable" });
    };
    child.once("exit", clear);
    child.on("error", clear);
    child.on("message", value => {
      if (this.child !== child || !value || typeof value !== "object") return;
      const reply = value as WebRuntimeResponse & { id?: number };
      if (typeof reply.id === "number" && typeof reply.status === "string") this.pending.get(reply.id)?.(reply);
    });
    this.starting = once(child, "message", { signal: AbortSignal.timeout(DEADLINE_MS) })
      .then(([message]) => {
        if (message?.status !== "ready") throw new Error("Web Host rejected the profile");
      })
      .catch(error => {
        if (this.child === child) {
          clear();
          if (child.connected) child.disconnect();
          // This child never acknowledged ownership.
          child.kill();
        }
        throw error;
      })
      .finally(() => { this.starting = undefined; });
    return this.starting;
  }

  async request(operation: "status" | "account" | "manual", conversationUrl?: string): Promise<WebRuntimeResponse> {
    await this.starting;
    const child = this.child;
    if (!child?.connected) return { status: "unavailable" };
    return new Promise(resolve => {
      const id = ++this.nextId;
      const finish = (value: WebRuntimeResponse) => {
        clearTimeout(timer);
        this.pending.delete(id);
        resolve(value);
      };
      const timer = setTimeout(() => finish({ status: "unavailable" }), DEADLINE_MS);
      this.pending.set(id, finish);
      child.send({ id, operation, conversationUrl }, error => {
        if (error) finish({ status: "unavailable" });
      });
    });
  }

  async stop(): Promise<void> {
    await this.starting?.catch(() => {});
    const child = this.child;
    if (!child) return;
    if (!child.connected) throw new Error("Web Host is disconnected");
    const exited = once(child, "exit", { signal: AbortSignal.timeout(DEADLINE_MS) });
    child.send({ id: ++this.nextId, operation: "shutdown" });
    const [status] = await exited;
    if (status !== 0) throw new Error("Web Host failed to close");
  }
}
