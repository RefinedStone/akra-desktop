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
  private rendererNeedsCleanup = true;
  private disposed = false;

  constructor(private readonly options: GatewayWindowSessionOptions) {}

  ready(): void {
    if (this.disposed || this.options.role.kind !== "main") return;
    this.resetRenderer();
    this.attach();
  }

  hasLocalConnection(): boolean {
    return this.bindings.get(undefined)?.connection !== undefined;
  }

  openRemote(host: string): void {
    if (this.disposed || (this.options.role.kind === "dot" && this.options.role.host !== host)) return;
    this.attach(host);
  }

  closeRemote(host: string): void {
    this.release(host);
  }

  send(text: string, host?: string): void {
    this.bindings.get(host)?.connection?.send(text);
  }

  resetRenderer(): void {
    // Retire every generation before closing any of its transports. close() can invoke a callback.
    const retired = [...this.bindings.values()];
    this.bindings.clear();
    for (const { connection } of retired) connection?.close();
    if (!this.rendererNeedsCleanup) return;
    this.rendererNeedsCleanup = false;
    this.options.closeRendererResources(this.options.owner);
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.resetRenderer();
  }

  private release(host: string | undefined): void {
    const binding = this.bindings.get(host);
    this.bindings.delete(host);
    binding?.connection?.close();
  }

  private attach(host?: string): void {
    this.rendererNeedsCleanup = true;
    this.release(host);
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
