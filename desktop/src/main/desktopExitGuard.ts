import { app, dialog, Menu, Tray, type BrowserWindow, type NativeImage } from "electron";

import { UNSAVED_TEXTS, type UnsavedText } from "../shared/bridge";

export interface WindowWork {
  browser: string[];
  ui: string[];
  cli: boolean;
  reservations: number;
  unsaved: readonly UnsavedText[];
  terminals: number;
}

const TEXT_NAMES: Record<UnsavedText, string> = {
  issue: "쓰던 이슈 글", task: "쓰던 작업 내용", taskSave: "결과를 확인하지 못한 작업 저장", commit: "쓰던 커밋 메시지", pullRequest: "쓰던 PR 글",
};
const textNames = (texts: readonly UnsavedText[]) => texts.map(kind => TEXT_NAMES[kind]).join(", ");

/** renderer 가 알린 값에서 아는 종류만 한 번씩 받는다. */
export const unsavedTexts = (value: unknown): readonly UnsavedText[] =>
  Array.isArray(value) ? UNSAVED_TEXTS.filter(kind => value.includes(kind)) : [];

// Never put page titles, prompts, URLs or shell command lines in the OS dialog.
function describe(window: BrowserWindow, work: WindowWork): string[] {
  const id = (thread: string) => /^[\w.:-]{1,80}$/.test(thread) ? thread : "(ID 생략)";
  // Summarize *within* a kind, never cut off a later owner or a different kind.
  const threads = ([first, ...rest]: string[]) => "대화 " + id(first!) + (rest.length ? " 외 " + rest.length + "건" : "");
  const items = [
    ...(work.browser.length ? ["내장 브라우저 · " + threads(work.browser)] : []),
    ...(work.ui.length ? ["화면 조작 요청 · " + threads(work.ui) + " (창을 숨기면 응답이 늦어질 수 있음)"] : []),
    ...(work.cli ? ["외부 CLI 화면 요청·승인 대기 (트레이로 숨겨도 연결 종료)"] : []),
    ...(work.terminals ? ["내장 터미널 " + work.terminals + "개"] : []),
    ...(work.reservations ? ["예약 입력 " + (work.reservations >= 10_000 ? "10,000건 이상" : work.reservations + "건") +
      " (창을 닫으면 목록 삭제)"] : []),
    ...(work.unsaved.length ? [textNames(work.unsaved) + " (저장되지 않아 사라짐)"] : []),
  ];
  return items.length ? ["창 " + window.id + " · " + items.join(" / ")] : [];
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
        detail: [...lines,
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

  /** Reloading replaces the page, so only text that lives in the page is asked about. */
  allowReload(window: BrowserWindow): boolean {
    if (this.asking) return false;
    const { unsaved } = this.workFor(window.webContents.id);
    if (!unsaved.length) return true;
    this.asking = true;
    try {
      return dialog.showMessageBoxSync(window, {
        type: "warning", buttons: ["취소", "새로 고침"], defaultId: 0, cancelId: 0, noLink: true,
        message: "화면을 새로 고치면 저장하지 않은 글이 사라집니다.", detail: textNames(unsaved),
      }) === 1;
    } catch {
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
