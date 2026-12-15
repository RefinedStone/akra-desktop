import { app, dialog, Menu, Tray, type BrowserWindow, type NativeImage } from "electron";

export interface WindowWork {
  browser: string[];
  ui: string[];
  terminals: number;
}

// Never put page titles, prompts, URLs or shell command lines in the OS dialog.
function describe(window: BrowserWindow, work: WindowWork): string[] {
  const id = (thread: string) => /^[\w.:-]{1,80}$/.test(thread) ? thread : "(ID 생략)";
  const lines = [
    ...work.browser.map(thread => "내장 브라우저 · 대화 " + id(thread)),
    ...work.ui.map(thread => "화면 조작 요청 · 대화 " + id(thread)),
    ...(work.terminals ? ["내장 터미널 " + work.terminals + "개"] : []),
  ];
  return lines.map(line => "창 " + window.id + " · " + line);
}

/** Both the window close and application quit hooks run before any owner is released. */
export class DesktopExitGuard {
  private asking = false;
  private icon?: NativeImage;
  private tray?: Tray;
  private readonly hidden = new Set<BrowserWindow>();

  constructor(private readonly workFor: (owner: number) => WindowWork) {}

  prepareTray(): void {
    // On Linux an installed status-icon host cannot be assumed. Never strand a hidden window.
    if (process.platform === "win32" || process.platform === "darwin") {
      void app.getFileIcon(process.execPath, { size: "small" }).then(icon => {
        if (!icon.isEmpty()) this.icon = icon;
      }).catch(() => {});
    }
  }

  allow(windows: BrowserWindow[], quit: boolean): boolean {
    if (this.asking) return false;
    const live = windows.filter(window => !window.isDestroyed() && !window.webContents.isDestroyed());
    const lines = live.flatMap(window => describe(window, this.workFor(window.webContents.id)));
    if (!lines.length) return true;
    this.asking = true;
    try {
      const buttons = ["취소", ...(this.icon ? ["트레이로 최소화"] : []), quit ? "종료" : "창 닫기"];
      const options: Electron.MessageBoxSyncOptions = {
        type: "warning", buttons, defaultId: 0, cancelId: 0, noLink: true,
        message: (quit ? "앱을 종료하면" : "창을 닫으면") + " 다음 작업이 중단될 수 있습니다.",
        detail: [...lines.slice(0, 8), ...(lines.length > 8 ? ["외 " + (lines.length - 8) + "건"] : []),
          "", "독립 실행 중인 목표는 계속됩니다. 다시 열면 기존 대화의 진행 상태를 먼저 확인하세요."].join("\n"),
      };
      const owner = live.find(window => window.isVisible());
      const choice = owner ? dialog.showMessageBoxSync(owner, options) : dialog.showMessageBoxSync(options);
      if (choice === buttons.length - 1) return true;
      if (choice === 1 && this.icon) this.keepInTray(live, this.icon);
      return false;
    } catch {
      // Loss of the modal's parent is not consent to stop another window's work.
      return false;
    } finally {
      this.asking = false;
    }
  }

  private keepInTray(windows: BrowserWindow[], icon: NativeImage): void {
    if (!this.tray) {
      try {
        this.tray = new Tray(icon);
        this.tray.setToolTip("Akra ADE");
        this.tray.setContextMenu(Menu.buildFromTemplate([
          { label: "Akra ADE 열기", click: () => this.restore() },
          { label: "종료", click: () => app.quit() },
        ]));
        this.tray.on("click", () => this.restore());
      } catch {
        this.dispose();
        this.icon = undefined;
        dialog.showErrorBox("Akra ADE", "트레이를 열 수 없어 창을 유지합니다.");
        return;
      }
    }
    for (const window of windows) {
      if (window.isDestroyed() || this.hidden.has(window) || (!window.isVisible() && !window.isMinimized())) continue;
      this.hidden.add(window);
      const forget = () => {
        window.off("show", forget);
        window.off("closed", forget);
        this.hidden.delete(window);
        if (!this.hidden.size) this.dispose();
      };
      window.once("closed", forget);
      window.once("show", forget);
      window.hide();
    }
  }

  restore(): void {
    for (const window of [...this.hidden]) {
      if (window.isDestroyed()) continue;
      if (window.isMinimized()) window.restore();
      window.show();
    }
  }

  dispose(): void {
    this.tray?.destroy();
    this.tray = undefined;
  }
}
