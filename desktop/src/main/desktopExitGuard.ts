import { app, dialog, Menu, Tray, type BrowserWindow, type NativeImage } from "electron";

import { UNSAVED_TEXTS, type UnsavedText } from "../shared/bridge";
import { t } from "../shared/i18n";

export interface WindowWork {
  browser: string[];
  ui: string[];
  cli: boolean;
  reservations: number;
  /** 에이전트가 켜 둔 명령이다. 창이 닫혀 대화의 구독자가 없어지면 Codex 가 1분 뒤에 끝낸다. 트레이로 숨기면 계속 돈다. */
  commands: number;
  unsaved: readonly UnsavedText[];
  terminals: number;
}

const TEXT_NAMES: Record<UnsavedText, string> = {
  issue: t("main.unsavedIssue"), task: t("main.unsavedTask"), taskSave: t("main.unsavedTaskSave"), commit: t("main.unsavedCommit"), pullRequest: t("main.unsavedPullRequest"),
  image: t("main.unsavedImage"), draft: t("main.unsavedDraft"),
};
const textNames = (texts: readonly UnsavedText[]) => texts.map(kind => TEXT_NAMES[kind]).join(", ");

/** renderer 가 알린 값에서 아는 종류만 한 번씩 받는다. */
export const unsavedTexts = (value: unknown): readonly UnsavedText[] =>
  Array.isArray(value) ? UNSAVED_TEXTS.filter(kind => value.includes(kind)) : [];

// Never put page titles, prompts, URLs or shell command lines in the OS dialog.
function describe(window: BrowserWindow, work: WindowWork): string[] {
  const id = (thread: string) => /^[\w.:-]{1,80}$/.test(thread) ? thread : t("main.idOmitted");
  // Summarize *within* a kind, never cut off a later owner or a different kind.
  const threads = ([first, ...rest]: string[]) => rest.length ? t("main.threadsMore", { thread: id(first!), count: rest.length }) : t("main.threadNamed", { thread: id(first!) });
  const items = [
    ...(work.browser.length ? [t("main.workBrowser", { threads: threads(work.browser) })] : []),
    ...(work.ui.length ? [t("main.workScreen", { threads: threads(work.ui) })] : []),
    ...(work.cli ? [t("main.workCli")] : []),
    ...(work.terminals ? [t("main.workTerminals", { count: work.terminals })] : []),
    ...(work.commands ? [t("main.workCommands", { count: work.commands })] : []),
    ...(work.reservations ? [work.reservations >= 10_000 ? t("main.workQueuedMany") : t("main.workQueued", { count: work.reservations })] : []),
    ...(work.unsaved.length ? [t("main.workUnsaved", { texts: textNames(work.unsaved) })] : []),
  ];
  return items.length ? [t("main.windowWork", { window: window.id, work: items.join(" / ") })] : [];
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
      const buttons = [t("common.cancel"), ...(this.icon ? [t("main.toTray")] : []), quit ? t("main.quit") : t("main.closeWindow")];
      const options: Electron.MessageBoxSyncOptions = {
        type: "warning", buttons, defaultId: 0, cancelId: 0, noLink: true,
        message: quit ? t("main.askQuit") : t("main.askClose"),
        detail: [...lines,
          "", t("main.goalsContinue")].join("\n"),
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
        type: "warning", buttons: [t("common.cancel"), t("common.refresh")], defaultId: 0, cancelId: 0, noLink: true,
        message: t("main.askReload"), detail: textNames(unsaved),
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
          { label: t("main.openAkra"), click: () => this.restore() },
          { label: t("main.quit"), click: () => app.quit() },
        ]));
        this.tray.on("click", () => this.restore());
      } catch {
        this.dispose();
        this.icon = undefined;
        dialog.showErrorBox("Akra ADE", t("main.trayFailed"));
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
