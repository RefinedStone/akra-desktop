// 앱 창 안의 브라우저 보기이다 (R3). 창마다 WebContentsView 를 하나 두고, renderer 가 알려 준 자리에 놓는다.
// 브라우저 보기는 프로필별 세션(persist:akra-browser-<id>)을 쓴다. 앱 화면 renderer 의 세션과 보안 설정을 공유하지 않는다:
// 확대 전용 격리 preload, sandbox, contextIsolation, 권한 요청 거절, http(s) 밖으로의 이동 차단.
import { join } from "node:path";

import { type BrowserWindow, session, type Session, type WebContents, WebContentsView } from "electron";

import { type BrowserBounds, type BrowserSettingsChanged, type BrowserState, IPC_CHANNELS } from "../shared/bridge";
import { normalizeUrl, profilePartition } from "./browserSettings";

interface OwnerView {
  view: WebContentsView;
  profileId: string;
  window: BrowserWindow;
  visible: boolean;
  pageLastFocused: boolean;
  generation: number;
}

export interface BrowserAgentView {
  readonly contents: WebContents;
  readonly profileId: string;
  readonly visible: boolean;
  readonly generation: number;
}

export type BrowserViewChange = "shown" | "hidden" | "closed" | "replaced";

const hardenedSessions = new WeakSet<Session>();

/** 프로필 세션에 한 번만 건다. 사이트의 카메라, 알림 같은 권한 요청은 모두 거절한다. */
function hardenSession(target: Session): void {
  if (hardenedSessions.has(target)) return;
  hardenedSessions.add(target);
  target.setPermissionRequestHandler((_contents, _permission, callback) => callback(false));
  target.setPermissionCheckHandler(() => false);
}

function isWebUrl(url: string): boolean {
  return url.startsWith("https://") || url.startsWith("http://") || url === "about:blank";
}

/**
 * renderer 는 자리를 CSS 픽셀로 보낸다. 앱을 확대하면 CSS 픽셀 하나가 창의 픽셀 `scale` 개이다. 그래서 곱한다
 * (plan 26 Z3).
 */
function clampBounds(bounds: BrowserBounds, scale: number): Electron.Rectangle {
  const value = (number: unknown) => (typeof number === "number" && Number.isFinite(number) ? Math.max(0, Math.round(number * scale)) : 0);
  return { x: value(bounds?.x), y: value(bounds?.y), width: value(bounds?.width), height: value(bounds?.height) };
}

export class BrowserPanelService {
  private readonly views = new Map<number, OwnerView>();
  private readonly listeners = new Set<(ownerId: number, change: BrowserViewChange) => void>();
  private generation = 0;

  onViewChange(listener: (ownerId: number, change: BrowserViewChange) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  forAgent(ownerId: number): BrowserAgentView | null {
    const entry = this.views.get(ownerId);
    return entry && !entry.view.webContents.isDestroyed()
      ? { contents: entry.view.webContents, profileId: entry.profileId, visible: entry.visible, generation: entry.generation }
      : null;
  }

  hasPageFocus(ownerId: number): boolean {
    const entry = this.views.get(ownerId);
    return !!entry?.visible && !entry.view.webContents.isDestroyed()
      && (entry.view.webContents.isFocused() || entry.pageLastFocused);
  }

  private changed(ownerId: number, change: BrowserViewChange): void {
    for (const listener of this.listeners) listener(ownerId, change);
  }

  /** `onCreate` 는 브라우저 보기를 만들 때마다 부른다. main 이 오른쪽 클릭 메뉴를 건다. */
  constructor(private readonly onCreate: (contents: WebContents, owner: BrowserWindow) => void = () => undefined) {}

  /** 브라우저 보기를 보이거나 프로필을 바꾼다. 프로필이 바뀌면 그 프로필의 세션으로 보기를 새로 만든다. */
  show(ownerId: number, window: BrowserWindow, profileId: string, bounds: BrowserBounds, url: string | null): BrowserState {
    let entry = this.views.get(ownerId);
    if (entry && entry.profileId !== profileId) {
      this.close(ownerId, "replaced");
      entry = undefined;
    }
    if (!entry) {
      entry = this.create(ownerId, window, profileId);
    }
    entry.view.setBounds(clampBounds(bounds, window.webContents.getZoomFactor()));
    entry.view.setVisible(true);
    if (!entry.visible) {
      entry.visible = true;
      this.changed(ownerId, "shown");
    }
    if (url) {
      this.navigate(ownerId, url);
    }
    return this.state(entry);
  }

  setBounds(ownerId: number, bounds: BrowserBounds): void {
    const entry = this.views.get(ownerId);
    if (entry && !entry.window.isDestroyed()) entry.view.setBounds(clampBounds(bounds, entry.window.webContents.getZoomFactor()));
  }

  hide(ownerId: number): void {
    const entry = this.views.get(ownerId);
    if (!entry) return;
    entry.visible = false;
    entry.pageLastFocused = false;
    this.changed(ownerId, "hidden");
    entry.view.setVisible(false);
  }

  /** 주소창 입력을 연다. 열 수 없는 주소이면 false 이다. */
  navigate(ownerId: number, input: unknown): boolean {
    const entry = this.views.get(ownerId);
    const url = typeof input === "string" ? normalizeUrl(input) : null;
    if (!entry || !url) return false;
    void entry.view.webContents.loadURL(url).catch(() => undefined);
    return true;
  }

  command(ownerId: number, command: unknown): void {
    const contents = this.views.get(ownerId)?.view.webContents;
    if (!contents) return;
    if (command === "back" && contents.navigationHistory.canGoBack()) contents.navigationHistory.goBack();
    if (command === "forward" && contents.navigationHistory.canGoForward()) contents.navigationHistory.goForward();
    if (command === "reload") contents.reload();
    if (command === "stop") contents.stop();
  }

  /** 창이 닫히면 그 창의 브라우저 보기를 닫는다. WebContentsView 의 webContents 는 직접 닫아야 한다. */
  close(ownerId: number, change: "closed" | "replaced" = "closed"): void {
    const entry = this.views.get(ownerId);
    if (!entry) return;
    this.views.delete(ownerId);
    this.changed(ownerId, change);
    if (!entry.window.isDestroyed()) entry.window.contentView.removeChildView(entry.view);
    if (!entry.view.webContents.isDestroyed()) entry.view.webContents.close();
  }

  /**
   * 프로필의 페이지를 모든 창에서 닫고 `remove` 를 한다. 살아 있는 페이지는 지운 쿠키를 다시 쓴다. `remove` 가 실패해도 화면이
   * 보기를 다시 열게 알린다.
   */
  async removeProfile(profileId: string, remove: () => Promise<unknown>): Promise<void> {
    const windows = [...this.views.values()].map((entry) => entry.window);
    try {
      await Promise.all([...this.views].map(async ([ownerId, { view, profileId: used }]) => {
        if (used !== profileId || view.webContents.isDestroyed()) return;
        const gone = new Promise<void>((done) => view.webContents.once("destroyed", () => done()));
        this.close(ownerId);
        await gone;
      }));
      await remove();
    } finally {
      const changed: BrowserSettingsChanged = { settingsChanged: true };
      for (const window of windows) if (!window.isDestroyed()) window.webContents.send(IPC_CHANNELS.browserState, changed);
    }
  }

  private create(ownerId: number, window: BrowserWindow, profileId: string): OwnerView {
    const partition = profilePartition(profileId);
    hardenSession(session.fromPartition(partition));
    const view = new WebContentsView({
      webPreferences: {
        partition, sandbox: true, contextIsolation: true, nodeIntegration: false,
        preload: join(__dirname, "../preload/browserPageZoom.js"),
      },
    });
    const entry: OwnerView = { view, profileId, window, visible: false, pageLastFocused: false, generation: ++this.generation };
    this.views.set(ownerId, entry);
    window.contentView.addChildView(view);

    const contents = view.webContents;
    // A native menu can make the window non-key while keeping the page as the last focused surface.
    const focusPage = () => { if (entry.visible) entry.pageLastFocused = true; };
    const focusApp = () => { entry.pageLastFocused = false; };
    const appMouseDown = (_event: unknown, mouse: Electron.MouseInputEvent) => {
      if (mouse.type === "mouseDown") focusApp();
    };
    contents.on("focus", focusPage);
    contents.on("before-mouse-event", (_event, mouse) => {
      if (mouse.type === "mouseDown") focusPage();
    });
    const appContents = window.webContents;
    appContents.on("focus", focusApp);
    appContents.on("before-mouse-event", appMouseDown);
    contents.once("destroyed", () => {
      appContents.removeListener("focus", focusApp);
      appContents.removeListener("before-mouse-event", appMouseDown);
    });
    const report = () => {
      const owner = this.views.get(ownerId);
      if (owner === entry && !window.isDestroyed()) {
        window.webContents.send(IPC_CHANNELS.browserState, this.state(entry));
      }
    };
    contents.on("will-navigate", (event, url) => {
      if (!isWebUrl(url)) event.preventDefault();
    });
    // 새 창은 열지 않고 같은 보기에서 연다. 빈 팝업은 보일 것이 없으므로 지금 페이지를 지우지 않는다.
    contents.setWindowOpenHandler(({ url }) => {
      if (url !== "about:blank" && isWebUrl(url)) void contents.loadURL(url).catch(() => undefined);
      return { action: "deny" };
    });
    for (const event of ["did-start-loading", "did-stop-loading", "did-navigate", "did-navigate-in-page", "page-title-updated"] as const) {
      contents.on(event as "did-start-loading", report);
    }
    contents.on("did-fail-load", (_event, code, description, url, isMainFrame) => {
      // -3 은 사용자가 다른 주소로 옮겨 가서 취소된 경우이다.
      if (isMainFrame && code !== -3 && !window.isDestroyed()) {
        window.webContents.send(IPC_CHANNELS.browserState, { ...this.state(entry), error: `${description} (${url})` });
      }
    });
    this.onCreate(contents, window);
    return entry;
  }

  private state(entry: OwnerView): BrowserState {
    const contents = entry.view.webContents;
    return {
      profileId: entry.profileId,
      url: contents.getURL(),
      title: contents.getTitle(),
      loading: contents.isLoading(),
      canGoBack: contents.navigationHistory.canGoBack(),
      canGoForward: contents.navigationHistory.canGoForward(),
      error: null,
    };
  }
}
