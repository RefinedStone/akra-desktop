import type { ConnectionState } from "../shared/bridge";
import type { GatewayConnectionOptions } from "./gatewayConnection";

type Connection = { start(): void; close(): void; send(text: string): boolean };
type Binding = { connection?: Connection };

export interface GatewayWindowSessionOptions {
  owner: number;
  role: { kind: "main" } | { kind: "dot"; host: string };
  resolve(): { endpoint: string; startDaemon?: () => void };
  connect(options: GatewayConnectionOptions): Connection;
  onMessage(host: string | undefined, text: string): void;
  onState(host: string | undefined, state: ConnectionState): void;
  onLocalState(owner: number, state: ConnectionState, launchFailed: boolean): void;
  closeRendererResources(owner: number): void;
}

/** One registered app window owns its local and named-host transports. Each binding is a generation. */
export class GatewayWindowSession {
  private readonly bindings = new Map<string | undefined, Binding>();
  private document: { ready: boolean } | undefined;
  private disposed = false;
  /** Hosts to attach again after a Gateway restart. The Gateway stops only when no client is attached. */
  private paused: Set<string | undefined> | undefined;

  constructor(private readonly options: GatewayWindowSessionOptions) {}

  documentCommitted(): void {
    if (this.disposed) return;
    this.retireDocument();
    if (!this.disposed) this.document = { ready: false };
  }

  ready(): void {
    const document = this.document;
    if (!document || this.options.role.kind !== "main") return;
    // A renderer can reinitialize without changing the document, too.
    if (document.ready || this.bindings.size > 0) this.releaseRendererResources();
    if (this.document !== document) return;
    document.ready = true;
    this.attach();
  }

  hasLocalConnection(): boolean {
    return this.bindings.get(undefined)?.connection !== undefined;
  }

  openRemote(host: string): void {
    if (!this.document || (this.options.role.kind === "dot" && this.options.role.host !== host)) return;
    this.attach(host);
  }

  closeRemote(host: string): void {
    this.release(host);
  }

  send(text: string, host?: string): void {
    this.bindings.get(host)?.connection?.send(text);
  }

  /** Closes the transports but keeps the document's native resources. The result attaches the same hosts again. */
  pause(): () => void {
    const hosts = [...this.bindings.keys()];
    const paused = this.paused = new Set(hosts);
    for (const host of hosts) {
      this.release(host, false);
      const state: ConnectionState = { phase: "disconnected", endpoint: "" };
      if (host === undefined) this.options.onLocalState(this.options.owner, state, false);
      this.options.onState(host, state);
    }
    return () => {
      if (this.paused !== paused) return;
      this.paused = undefined;
      for (const host of paused) this.attach(host);
    };
  }

  retireDocument(): void {
    if (!this.document) return;
    // Renderer-owned resources can predate Gateway ready/open, so document lifetime owns cleanup.
    this.document = undefined;
    this.releaseRendererResources();
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.retireDocument();
  }

  private releaseRendererResources(): void {
    // Retire every generation before closing any of its transports. close() can invoke a callback.
    const retired = [...this.bindings.values()];
    this.bindings.clear();
    this.paused?.clear();
    for (const { connection } of retired) connection?.close();
    this.options.closeRendererResources(this.options.owner);
  }

  private release(host: string | undefined, forget = true): void {
    const binding = this.bindings.get(host);
    this.bindings.delete(host);
    if (forget) this.paused?.delete(host);
    binding?.connection?.close();
  }

  private attach(host?: string): void {
    this.release(host);
    if (this.paused) {
      this.paused.add(host);
      return;
    }
    const binding: Binding = {};
    this.bindings.set(host, binding);
    const isCurrent = () => this.bindings.get(host) === binding;
    const onState = (state: ConnectionState, launchFailed = false) => {
      if (!isCurrent()) return;
      if (host === undefined) this.options.onLocalState(this.options.owner, state, launchFailed);
      if (isCurrent()) this.options.onState(host, state);
    };

    let launch: ReturnType<GatewayWindowSessionOptions["resolve"]>;
    try {
      launch = this.options.resolve();
    } catch (error) {
      onState({ phase: "disconnected", endpoint: "", detail: error instanceof Error ? error.message : String(error) }, true);
      return;
    }

    binding.connection = this.options.connect({
      endpoint: launch.endpoint,
      ...(host === undefined ? { startDaemon: launch.startDaemon } : { host }),
      onMessage: text => {
        if (isCurrent()) this.options.onMessage(host, text);
      },
      onState,
    });
    binding.connection.start();
  }
}
