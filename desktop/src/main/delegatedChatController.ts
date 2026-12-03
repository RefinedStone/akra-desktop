import type { DelegatedChatSettingsReason, DelegatedChatSettingsState } from "../shared/delegatedChatSettings";
import type { DelegatedChatPreference } from "./delegatedChatSettingsStore";
import type { TunnelInstall } from "./delegatedTunnelStatus";

export interface DelegatedChatRuntime {
  /** Must fence new effects synchronously, before returning the shutdown promise. */
  close(): Promise<void>;
}

export function delegatedChatEnvironmentAllowed(options: {
  blueprint: boolean; hidden: boolean; rendererUrl?: string; debugging: boolean;
  argv: string[]; execArgv: string[]; nodeOptions?: string;
}): boolean {
  return !options.blueprint && !options.hidden && !options.rendererUrl && !options.debugging
    && ![...options.argv, ...options.execArgv].some(arg => /^--(?:inspect|remote-debugging)/.test(arg))
    && !/(?:^|\s)--inspect/.test(options.nodeOptions ?? "");
}

/** One app-wide owner: disabling fences immediately; a replacement waits for the old host lease. */
export class DelegatedChatController {
  private state: DelegatedChatSettingsState;
  private runtime: DelegatedChatRuntime | undefined;
  private generation = 0;
  private starting: { generation: number; promise: Promise<DelegatedChatSettingsState> } | undefined;
  private retiring: Promise<void> = Promise.resolve();
  private retirePending = false;
  private stopFailed = false;
  private closed = false;

  constructor(private readonly options: {
    preference: DelegatedChatPreference;
    allowed(): boolean;
    save(enabled: boolean): void;
    installation(): Promise<TunnelInstall>;
    start(): DelegatedChatRuntime;
    changed(state: DelegatedChatSettingsState): void;
  }) {
    this.state = {
      enabled: options.preference.enabled,
      active: false,
      reason: options.preference.error ?? (!options.allowed() ? "restricted_environment"
        : options.preference.enabled ? "starting" : "disabled"),
      revision: 0,
    };
  }

  snapshot(): DelegatedChatSettingsState { return { ...this.state }; }

  /** expectedRevision binds a native confirmation to the unchanged setting it displayed. */
  setEnabled(enabled: boolean, expectedRevision?: number): Promise<DelegatedChatSettingsState> {
    if (this.closed || (enabled && expectedRevision !== undefined && expectedRevision !== this.state.revision)) {
      return Promise.resolve(this.snapshot());
    }
    if (!enabled) {
      ++this.generation;
      this.starting = undefined;
      const generation = this.generation;
      // Both the browser and reverse driver are fenced before any file write or await.
      const retired = this.stopRuntime();
      let reason: DelegatedChatSettingsReason = this.retirePending ? "stopping" : "disabled";
      try { this.options.save(false); } catch { reason = "settings_save_failed"; }
      this.publish(false, false, reason);
      return retired.then(() => {
        if (generation === this.generation && this.state.reason === "stopping") this.publish(false, false, "disabled");
        return this.snapshot();
      }, () => {
        if (generation === this.generation && this.state.reason !== "settings_save_failed") this.publish(false, false, "stop_failed");
        return this.snapshot();
      });
    }
    if (this.stopFailed) {
      this.publish(this.state.enabled, false, this.state.reason === "settings_save_failed" ? "settings_save_failed" : "stop_failed");
      return Promise.resolve(this.snapshot());
    }
    if (!this.options.allowed()) {
      this.publish(this.state.enabled, false, "restricted_environment");
      return Promise.resolve(this.snapshot());
    }
    if (this.state.enabled) return this.refresh();
    try {
      this.options.save(true);
    } catch {
      this.publish(false, false, "settings_save_failed");
      return Promise.resolve(this.snapshot());
    }
    ++this.generation;
    this.publish(true, false, "starting");
    return this.refresh();
  }

  /** Retry after a local install/repair or app startup, without changing the user's preference. */
  refresh(): Promise<DelegatedChatSettingsState> {
    if (this.closed || !this.state.enabled) return Promise.resolve(this.snapshot());
    if (!this.options.allowed()) {
      ++this.generation;
      this.starting = undefined;
      void this.stopRuntime().catch(() => {});
      this.publish(true, false, "restricted_environment");
      return Promise.resolve(this.snapshot());
    }
    if (this.runtime) return Promise.resolve(this.snapshot());
    if (this.starting) return this.starting.promise;
    const generation = this.generation;
    this.publish(true, false, "starting");
    const current = () => !this.closed && generation === this.generation && this.state.enabled;
    const promise = (async () => {
      try {
        await this.retiring;
        if (!current()) return this.snapshot();
        const install = await this.options.installation();
        if (!current()) return this.snapshot();
        if (!this.options.allowed()) {
          this.publish(true, false, "restricted_environment");
        } else if (install !== "ready") {
          this.publish(true, false, install === "missing" ? "tunnel_missing" : "tunnel_invalid");
        } else {
          this.runtime = this.options.start();
          this.publish(true, true, null);
        }
      } catch {
        if (current()) this.publish(true, false, this.stopFailed ? "stop_failed" : "start_failed");
      } finally {
        if (this.starting?.generation === generation) this.starting = undefined;
      }
      return this.snapshot();
    })();
    this.starting = { generation, promise };
    return promise;
  }

  close(): Promise<void> {
    if (!this.closed) {
      this.closed = true;
      ++this.generation;
      this.starting = undefined;
      const retired = this.stopRuntime();
      this.publish(false, false, "disabled");
      return retired;
    }
    return this.retiring;
  }

  private stopRuntime(): Promise<void> {
    const runtime = this.runtime;
    this.runtime = undefined;
    if (runtime) {
      let closing: Promise<void>;
      try { closing = runtime.close(); } catch (error) { closing = Promise.reject(error); }
      this.retirePending = true;
      const retired = Promise.all([this.retiring, closing]).then(() => {});
      this.retiring = retired;
      void retired.then(() => {
        if (this.retiring === retired) this.retirePending = false;
      }, () => { this.stopFailed = true; });
    }
    return this.retiring;
  }

  private publish(enabled: boolean, active: boolean, reason: DelegatedChatSettingsReason): void {
    this.state = { enabled, active, reason, revision: this.state.revision + 1 };
    this.options.changed(this.snapshot());
  }
}
