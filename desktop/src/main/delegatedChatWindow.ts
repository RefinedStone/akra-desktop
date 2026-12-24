import { BaseWindow, BrowserWindow, session, WebContentsView } from "electron";

import { detachDelegatedChatDebugger } from "./delegatedChatPage";

export const DELEGATED_CHAT_PARTITION = "persist:akra-delegated-chat-v1";
export const DELEGATED_CHAT_URL = "https://chatgpt.com/";
const CHALLENGE_ORIGIN = "https://challenges.cloudflare.com";

export function isDelegatedChatNavigation(url: string, opts: {
  chatOrigin: string;
  manual: boolean;
  mainFrame: boolean;
}): boolean {
  try {
    const destination = new URL(url);
    if (destination.protocol !== "https:" || destination.username || destination.password) return false;
    // A person signing in may pass through any identity provider (Google, Apple, Microsoft) and its frames.
    if (opts.manual) return true;
    return destination.origin === opts.chatOrigin
      || (!opts.mainFrame && destination.origin === CHALLENGE_ORIGIN);
  } catch {
    return false;
  }
}

/** This view has no preload, tools, or renderer-facing automation interface. */
export class DelegatedChatWindow {
  private window: BaseWindow | undefined;
  private view: WebContentsView | undefined;
  private manual = false;
  /** The view shows Chromium's error page. `getURL()` still names the page that did not load. */
  private loadFailed = false;
  private generation = 0;
  private automationAbort = new AbortController();
  private policyInstalled = false;
  private emulatedContents: Electron.WebContents | undefined;
  private readonly popups = new Set<BrowserWindow>();
  private readonly origin: string;
  private readonly startUrl: string;

  constructor(startUrl = DELEGATED_CHAT_URL, private readonly manualClosed?: () => void) {
    this.startUrl = startUrl;
    this.origin = new URL(startUrl).origin;
  }

  get isManual(): boolean {
    return this.manual;
  }

  get automationGeneration(): number {
    return this.generation;
  }

  get automationSignal(): AbortSignal {
    return this.automationAbort.signal;
  }

  watchPowerTransitions(powerMonitor: Pick<Electron.PowerMonitor, "on">): void {
    // Reopen the page port after a power event so in-flight input cannot reuse its old checks.
    const invalidate = () => this.invalidateAutomation();
    powerMonitor.on("lock-screen", invalidate);
    powerMonitor.on("unlock-screen", invalidate);
    powerMonitor.on("suspend", invalidate);
    powerMonitor.on("resume", invalidate);
  }

  private invalidateAutomation(): void {
    this.generation++;
    this.automationAbort.abort();
    this.automationAbort = new AbortController();
  }

  /** Only disable emulation on a view which actually enabled it. Electron
   * on Windows can terminate the process when disabling a fresh view. */
  enableAutomationEmulation(contents: Electron.WebContents, params: Parameters<Electron.WebContents["enableDeviceEmulation"]>[0]): void {
    contents.enableDeviceEmulation(params);
    this.emulatedContents = contents;
  }

  ownsPopup(window: BrowserWindow): boolean {
    return this.popups.has(window);
  }

  getContents(): Electron.WebContents {
    if (this.view && !this.view.webContents.isDestroyed()) return this.view.webContents;
    this.window?.destroy();
    const chatSession = session.fromPartition(DELEGATED_CHAT_PARTITION);
    if (!this.policyInstalled) {
      chatSession.setPermissionCheckHandler(() => false);
      chatSession.setPermissionRequestHandler((_contents, _permission, respond) => respond(false));
      chatSession.setDevicePermissionHandler(() => false);
      chatSession.setDisplayMediaRequestHandler((_request, respond) => respond(null));
      chatSession.on("will-download", (event) => event.preventDefault());
      this.policyInstalled = true;
    }
    const window = new BaseWindow({
      width: 1000,
      height: 780,
      title: "Akra · Delegated ChatGPT",
      show: false,
    });
    const view = new WebContentsView({
      webPreferences: {
        session: chatSession,
        sandbox: true,
        contextIsolation: true,
        nodeIntegration: false,
        webSecurity: true,
        webviewTag: false,
        devTools: false,
        backgroundThrottling: false,
      },
    });
    this.window = window;
    this.view = view;
    const contents = view.webContents;
    this.protect(contents);
    const clearEmulation = () => {
      if (this.emulatedContents === contents) this.emulatedContents = undefined;
    };
    contents.on("render-process-gone", clearEmulation);
    contents.once("destroyed", clearEmulation);
    this.loadFailed = false;
    contents.on("did-fail-load", (_event, _code, _description, _url, mainFrame) => {
      if (mainFrame) this.loadFailed = true;
    });
    contents.on("did-navigate", () => { this.loadFailed = false; });
    // A manual login or challenge keeps control until the operator closes the window.
    window.on("close", (event) => {
      if (this.window !== window) return;
      event.preventDefault();
      window.hide();
      this.endManual();
    });
    window.once("closed", () => {
      if (!contents.isDestroyed()) contents.close();
      if (this.window !== window) return;
      this.window = undefined;
      this.view = undefined;
      this.endManual();
    });
    window.contentView.addChildView(view);
    const layout = () => {
      const { width, height } = window.getContentBounds();
      view.setBounds({ x: 0, y: 0, width, height });
    };
    window.on("resize", layout);
    layout();
    return contents;
  }

  async openForManualUse(conversationUrl?: string): Promise<boolean> {
    const contents = this.getContents();
    // Sign-in (including social providers) and challenge handling belong to the operator while the window is open.
    // Detach first so the current automation hears it; a failed detach still revokes automation.
    try {
      detachDelegatedChatDebugger(contents);
    } finally {
      this.manual = true;
      this.invalidateAutomation();
      // The person sees the real window size, not the automation viewport.
      if (this.emulatedContents === contents) {
        this.emulatedContents = undefined;
        if (!contents.isDestroyed() && contents.getURL() && contents.getURL() !== "about:blank") {
          contents.disableDeviceEmulation();
        }
      }
    }
    // Inspect the live document rather than reloading it. Even an apparently
    // empty composer is not proof that navigation preserves a draft or a
    // running request. Only an error page or a blank, non-navigating view can load automatically.
    const current = contents.getURL();
    const blank = current === "" || current === "about:blank";
    const target = conversationUrl ?? this.startUrl;
    const load = this.loadFailed || (blank && !contents.isLoadingMainFrame());
    if (load) {
      this.loadFailed = false;
      // The window is open whatever the page does, and it shows a failed load itself.
      contents.loadURL(target).catch(() => {});
    }
    this.window?.show();
    contents.focus();
    if (load) return true;
    // If another document is present, leave it in the user's hands. The
    // caller must not claim the requested conversation was opened.
    return conversationUrl === undefined || current === conversationUrl;
  }

  close(): void {
    try {
      detachDelegatedChatDebugger(this.view?.webContents);
    } finally {
      const window = this.window;
      this.window = undefined;
      this.view = undefined;
      this.emulatedContents = undefined;
      this.endManual();
      this.invalidateAutomation();
      window?.destroy();
    }
  }

  private readonly guard = (event: { url: string; isMainFrame: boolean; preventDefault(): void }) => {
    if (!isDelegatedChatNavigation(event.url, {
      chatOrigin: this.origin,
      manual: this.manual,
      mainFrame: event.isMainFrame,
    })) event.preventDefault();
  };

  /** Only a person signing in may open a popup, such as a social sign-in window. It shares this partition. */
  private readonly openPopup = ({ url }: Electron.HandlerDetails): Electron.WindowOpenHandlerResponse => {
    if (!this.manual || !isDelegatedChatNavigation(url, { chatOrigin: this.origin, manual: true, mainFrame: true })) {
      return { action: "deny" };
    }
    return {
      action: "allow",
      overrideBrowserWindowOptions: {
        width: 620,
        height: 760,
        autoHideMenuBar: true,
        webPreferences: {
          partition: DELEGATED_CHAT_PARTITION,
          sandbox: true,
          contextIsolation: true,
          nodeIntegration: false,
          webSecurity: true,
          webviewTag: false,
          devTools: false,
        },
      },
    };
  };

  private protect(contents: Electron.WebContents): void {
    contents.setWindowOpenHandler(this.openPopup);
    contents.on("did-create-window", (popup) => {
      this.popups.add(popup);
      popup.once("closed", () => this.popups.delete(popup));
      this.protect(popup.webContents);
    });
    contents.on("will-attach-webview", (event) => event.preventDefault());
    contents.on("will-frame-navigate", this.guard);
    contents.on("will-redirect", this.guard);
  }

  /** Sign-in popups never outlive the manual session. */
  private endManual(): void {
    const wasManual = this.manual;
    this.manual = false;
    for (const popup of this.popups) popup.destroy();
    this.popups.clear();
    if (wasManual) this.manualClosed?.();
  }
}
