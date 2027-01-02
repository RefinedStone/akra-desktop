import { AgentAnswerClaims } from "./agentAnswerClaims";
import { revealStoragePath } from "./storageReveal";
import { reportAttention } from "./attentionBadge";
import { openEvidencePreview } from "./evidencePreview";
// Electron main: Gateway 문자열 중계와 native UI를 소유한다. 확인 프로토콜은 별도 utility process에서 처리한다.
import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { lstat, stat } from "node:fs/promises";
import { homedir } from "node:os";
import { isAbsolute, join, relative, resolve } from "node:path";
import { pathToFileURL } from "node:url";

import { app, type BaseWindow, BrowserWindow, clipboard, dialog, ipcMain, Menu, type MenuItemConstructorOptions, nativeTheme, net, powerMonitor, powerSaveBlocker, protocol, safeStorage, screen, session, shell, type IpcMainEvent, type IpcMainInvokeEvent, type WebContents, utilityProcess, webContents } from "electron";

import { command } from "../shared/commands";
import { language, t } from "../shared/i18n";
import { type BrowserBounds, type BrowserCloseRequested, type BrowserSettingsChanged, type GatewayRestart, IPC_CHANNELS, isDotId, isRemoteHostId, type TerminalOpenRequest, type UnsavedText } from "../shared/bridge";
import { isNotionPageUrl } from "../shared/notionLinks";
import { mergeSettings, shouldKeepAwake } from "../shared/settings";
import { isVaultRestoreTarget, vaultRestoreProfileHold } from "../shared/vaultRestore";
import { vaultRestorePowerHold } from "./vaultRestorePower";
import { BROWSER_PAGE_WHEEL_ZOOM, isZoomDirection, isZoomScope, stepZoomFactors, type ZoomDirection, type ZoomScope } from "../shared/zoom";
import { GatewayConnection } from "./gatewayConnection";
import { gatewayWindowEvents, isGatewayWindowSender, registerGatewayWindowIpc } from "./gatewayWindowIpc";
import { restartGateway, stopGateway } from "./gatewayRestart";
import { GatewayWindowSession } from "./gatewayWindowSession";
import { addHomebrewPath } from "./gatewayExecutablePath";
import { gitOperator } from "./gitOperator";
import { resolveAkraHome, resolveGatewayLaunchContext, startGatewayDaemon, type GatewayLaunchContext } from "./gatewayEndpoint";
import { readChatgptToolHosts } from "./chatgptToolHosts";
import { spawn as spawnPty } from "node-pty";

import { loadAppSettings, saveAppSettings } from "./appSettings";
import { BrowserPanelService } from "./browserPanel";
import { BrowserAgentService } from "./browserAgentService";
import { BrowserAgentTransport } from "./browserAgentTransport";
import { BrowserAutomation } from "./browserAgent/automation";
import { AgentUiRelay } from "./agentUiRelay";
import { DesktopExitGuard, unsavedTexts } from "./desktopExitGuard";
import { DesktopAgentPairing } from "./desktopAgentPairing";
import type { ToolBundle } from "../shared/browserAgent";
import { pageKeyAction } from "./browserPageKeys";
import { loadSettings, profilePartition, saveSettings, withoutProfile } from "./browserSettings";
import { contextMenuItems } from "./contextMenuItems";
import { delegatedChatHome } from "./delegatedChatDriver";
import { DelegatedChatController, delegatedChatEnvironmentAllowed } from "./delegatedChatController";
import { loadDelegatedChatPreference, saveDelegatedChatPreference } from "./delegatedChatSettingsStore";
import { listTunnelImages, previewTunnelImage } from "./tunnelImageJobs";
import { ManagedTunnelBundle } from "./managedTunnelBundle";
import { parseTunnelControlRequest } from "./managedTunnelControl";
import type { TunnelControlResult } from "../shared/tunnelMonitor";
import { connectWebRuntime, requestWebRuntime, type WebRuntimeResponse } from "./webRuntimeClient";
import { delegatedTunnelObservation } from "./delegatedTunnelStatus";
import { chatLeaseHome, observeDelegation } from "./hostLeaseState";
import { CHAT_CONVERSATION } from "../shared/delegatedChat";
import { isDotsCloudEnabled, setDotsCloudEnabled } from "./dotsSettings";
import { chosenEditor, findByAddress, findJetBrains, type FoundEditor, openWith, programFolders } from "./editors";
import { readBranchSummary, readCommitDiff, readGitHubRepository } from "./gitBranch";
import { commitStaged, stageAll } from "./gitCommit";
import { deleteMergedBranches, readMergedBranches } from "./gitBranchCleanup";
import { readGitChangedText } from "./gitChangedText";
import { readCommitPictures, readGitPictures } from "./gitPictures";
import { executePullRequest, executePush, fastForward, moveToNewBranch, fetchOrigin, planPullRequest, planPush, readFetchedAt, returnToBase } from "./gitPublish";
import { executeGitHunkPlan, planGitHunkAction, readGitHunks } from "./gitHunks";
import { findAnswerFiles, readAnswerDocument, readAnswerImage, resolveAnswerFile } from "./answerFile";
import { answerMediaUrl, MEDIA_SCHEME, serveAnswerMedia } from "./answerMedia";
import { gitRoots, realFolders } from "./gitRoots";
import { readFreeSpace } from "./freeSpace";
import { SearchModel } from "./searchModel";
import { executeGitFilePlan, planGitFileAction, readGitFileDiff, readGitStatus, resolveGitFile } from "./gitStatus";
import { readGitDiffContext } from "./gitDiffContext";
import { readGitHubSummary, readProject, readReviewPrompt } from "./githubService";
import { readCheckExcerpt, readFailedChecks, readReviewComments } from "./githubHandoff";
import { ProviderCredentialMigration } from "./providerCredentialMigration";
import { LegacyCredentialFiles } from "./providerLegacy";
import { createProviderMigrationSource } from "./providerMigrationSource";
import { openIssueAutomationPolicyFile } from "./issueAutomationPolicyFile";
import { IssueConfirmationQueue, IssueConfirmationService } from "./issueConfirmationService";
import { isCodexLoginUrl, isLinearIssueUrl } from "../shared/providerLinks";
import { SkillService } from "./skillService";
import { TerminalService } from "./terminalService";
import { VaultRestoreWindows } from "./vaultRestoreWindow";
import { inspectBackup } from "./vaultBackupPreview";
import { exportBackup } from "./vaultBackupExport";
import { createVaultRestoreSource } from "./vaultRestoreSource";
import { loadWindowState, saveWindowState, visibleBounds } from "./windowState";
import { DiagnosticsService } from "./diagnosticsService";
import { readDiagnosticLogs } from "./diagnosticLogs";

addHomebrewPath(process.env);

const gatewaySessions = new WeakMap<WebContents, { session: GatewayWindowSession; rendererUrl: string }>();
const diagnostics = new Map<number, DiagnosticsService>();
function diagnosticsFor(owner: number): DiagnosticsService {
  let service = diagnostics.get(owner);
  if (!service) {
    service = new DiagnosticsService({
      desktopVersion: app.getVersion(), electronVersion: process.versions.electron, nodeVersion: process.versions.node,
      platform: process.platform, readLogs: () => readDiagnosticLogs(process.cwd(), process.env.AKRA_TRACE_FILE),
    });
    diagnostics.set(owner, service);
  }
  return service;
}
const providerOperations = new Map<number, Set<AbortController>>();
function invalidateProviderOperations(owner: number): void {
  for (const operation of providerOperations.get(owner) ?? []) operation.abort();
  providerOperations.delete(owner);
}
const issueConfirmations = new Map<number, IssueConfirmationService>();
const issueConfirmationQueue = new IssueConfirmationQueue();
const terminals = new TerminalService(spawnPty);
const browsers = new BrowserPanelService((contents, owner) => {
  installContextMenu(contents);
  followPageZoom(contents, owner);
  handlePageKeys(contents, owner);
});
const desktopAgentPairing = new DesktopAgentPairing();
const agentUi = new AgentUiRelay((owner, request) => {
  const window = BrowserWindow.getAllWindows().find((entry) => entry.webContents.id === owner);
  if (!window || window.webContents.isDestroyed()) return false;
  window.webContents.send(IPC_CHANNELS.agentUiCall, request);
  return true;
});
/** 창마다 마지막으로 포커스한 순서이다. UI 도구의 대상 창을 고른다 (plan 36 §5.1). */
const focusOrder = new Map<number, number>();
let focusCounter = 0;
app.on("browser-window-focus", (_event, window) => { focusOrder.set(window.webContents.id, ++focusCounter); });
const browserAgents = new BrowserAgentService({
  command: process.execPath,
  args: [join(__dirname, "browserMcp.js")],
  view: (owner) => {
    const view = browsers.forAgent(owner);
    return view ? { generation: view.generation, visible: view.visible, profileId: view.profileId, url: view.contents.getURL(), title: view.contents.getTitle() } : null;
  },
  automation: (owner, onPause) => {
    const view = browsers.forAgent(owner);
    if (!view?.visible) throw new Error(t("main.openBrowserFirst"));
    return new BrowserAutomation(view.contents, onPause);
  },
  onViewChange: (listener) => browsers.onViewChange(listener),
  notify: (owner, state) => {
    const window = BrowserWindow.getAllWindows().find((window) => window.webContents.id === owner);
    if (window && !window.webContents.isDestroyed()) window.webContents.send(IPC_CHANNELS.browserAgentState, state);
  },
  lastFocused: (owners) => owners.reduce<number | null>((best, owner) =>
    best === null || (focusOrder.get(owner) ?? 0) > (focusOrder.get(best) ?? 0) ? owner : best, null),
  uiPolicy: () => ({ enabled: appSettings.agentUi, revision: agentUiSettingsRevision }),
  ui: (owner, request) => agentUi.call(owner, request),
  uiAsked: (thread) => {
    for (const window of BrowserWindow.getAllWindows()) {
      if (!window.webContents.isDestroyed()) window.webContents.send(IPC_CHANNELS.agentUiAsked, thread);
    }
  },
  uiChanged: (state) => {
    for (const window of BrowserWindow.getAllWindows()) {
      if (!window.webContents.isDestroyed()) window.webContents.send(IPC_CHANNELS.agentUiStateChanged, state);
    }
  },
}, (callbacks) => new BrowserAgentTransport({
  // The service constructs its broker before app.whenReady resolves the Gateway profile.
  resolveLaunch: () => {
    const launch = gatewayContext();
    return { command: launch.executable, environment: launch.env, cwd: launch.cwd };
  },
  ...callbacks,
}));
const browserSettingsPath = () => join(app.getPath("userData"), "browser-settings.json");
// Legacy ciphertext is read only by main after a private helper prepares its exact Gateway profile.
const providerCredentials = new ProviderCredentialMigration({
  files: new LegacyCredentialFiles(app.getPath("userData")),
  secrets: safeStorage,
  source: createProviderMigrationSource({ executable: () => gatewayContext().executable }),
  openExternal: url => shell.openExternal(url),
});
// 스킬 출처 장부, 스냅샷, 복구 저널은 userData 에 둔다 (#2383). 원본은 인증 없이 공개 GitHub 에서만 읽는다.
const skills = new SkillService({
  dataDir: join(app.getPath("userData"), "skill-sources"),
  home: homedir(),
  fetcher: (url, init) => net.fetch(url, { headers: init.headers, signal: init.signal, redirect: init.redirect, credentials: "omit" }),
});
// 지난 실행이 교체하다 멈췄으면 지금 이전 상태로 되돌린다.
skills.recover();

/**
 * 화면 시험용이다. 창을 보이지 않게 만들어 사용자가 쓰는 다른 앱 위로 올라오지 않게 한다.
 * 보이지 않는 창에서도 requestAnimationFrame 과 타이머가 돌도록 background throttling 을 끈다.
 */
const HIDDEN_WINDOWS = process.env.AKRA_DESKTOP_HIDDEN === "1";
// 숨긴 앱에는 답할 사람이 없다. 종료를 묻는 창은 사용자의 화면에 뜨고 앱도 끝나지 않으므로 마지막 단추("종료")로 답한다.
// 묻는 글을 보는 시험은 이 함수를 바꾼다 (`fixtures/exitAsk.mjs`).
// 다른 창도 답을 기다리는 동안 사용자의 화면에 남는다. 그래서 취소로 답한다. 고르는 시험은 그 함수를 바꾼다.
if (HIDDEN_WINDOWS) {
  dialog.showMessageBoxSync = (...args: unknown[]) => ((args.at(-1) as Electron.MessageBoxSyncOptions).buttons?.length ?? 1) - 1;
  dialog.showMessageBox = async (...args: unknown[]) => ({ response: (args.at(-1) as Electron.MessageBoxOptions).cancelId ?? 0, checkboxChecked: false });
  dialog.showOpenDialog = async () => ({ canceled: true, filePaths: [] });
  dialog.showSaveDialog = async () => ({ canceled: true, filePath: "" });
  // 다른 앱도 열지 않는다. 무엇을 열었는지 보는 시험은 이 함수를 바꾼다.
  shell.openExternal = async () => {};
  shell.openPath = async () => "";
  shell.showItemInFolder = () => {};
  app.getApplicationNameForProtocol = () => "";
  // Electron 이 잡지 않은 오류를 이 창으로 말한다.
  dialog.showErrorBox = (title, content) => console.error(title, content);
}

/** 창의 자리와 확대 값이다 (plan 26 W1, U-3). 화면 시험은 자기 userData 를 쓴다 (`needsUserData`). */
const windowStatePath = join(app.getPath("userData"), "window-state.json");
const windowState = loadWindowState(windowStatePath);

function persistWindowState(): void {
  saveWindowState(windowStatePath, windowState);
}

/** 앱 설정이다 (plan 26 U2). 창 상태와 같은 규칙으로 저장한다. */
const appSettingsPath = join(app.getPath("userData"), "app-settings.json");
let appSettings = loadAppSettings(appSettingsPath);
let agentUiSettingsRevision = 0;

/** 실행 중인 턴이 있다고 알린 창(webContents id)이다. */
const workingWindows = new Map<number, ReadonlySet<string> | null>();
/** 터미널이나 Codex 앱의 에이전트가 일한다고 알린 창이다. 잠자기만 막는다. */
const elsewhereWindows = new Set<number>();
const queuedByWindow = new Map<number, { reservations: number; commands: number }>();
/** 저장하지 않은 글이 있다고 알린 창(webContents id)과 글의 종류이다. 글은 받지 않는다. */
const unsavedWindows = new Map<number, readonly UnsavedText[]>();
const exitGuard = new DesktopExitGuard(owner => ({
  ...(queuedByWindow.get(owner) ?? { reservations: 0, commands: 0 }),
  unsaved: unsavedWindows.get(owner) ?? [],
  browser: browserAgents.exitThreads(owner, workingWindows.get(owner) ?? undefined),
  ui: agentUi.pendingThreads(owner, thread => browserAgents.lastUiOwner(owner, thread)),
  cli: desktopAgentPairing.hasPendingWork(owner),
  terminals: terminals.openCountOf(owner),
}));
let keepAwakeId: number | null = null;

/** 설정과 창들의 상태에 맞춰 잠자기 방지를 켜거나 끈다 (plan 26 W5). 화면은 꺼질 수 있고, 시스템만 깨어 있다. */
function updateKeepAwake(): void {
  const wanted = shouldKeepAwake(appSettings.keepAwake, workingWindows.size + elsewhereWindows.size > 0);
  if (wanted && keepAwakeId === null) {
    keepAwakeId = powerSaveBlocker.start("prevent-app-suspension");
  } else if (!wanted && keepAwakeId !== null) {
    powerSaveBlocker.stop(keepAwakeId);
    keepAwakeId = null;
  }
}

/** 화면 위 막대의 높이(CSS 픽셀, `app.css` 의 `.top-bar`)와 macOS 창 단추의 높이이다. */
const TOP_BAR_HEIGHT = 44;
const WINDOW_BUTTON_HEIGHT = 16;

/** macOS 창 단추를 위 막대의 가운데 높이에 둔다. 위 막대는 자기 확대 값만큼만 커진다. 본문 확대로는 움직이지 않는다. */
function windowButtonPosition(window: BrowserWindow | null): { x: number; y: number } {
  // 블루프린트 창의 위 막대는 확대하지 않는다.
  const zoom = window && mainWindows.has(window) ? (windowState.zooms.topbar ?? 1) : 1;
  return { x: 14, y: Math.max(2, Math.round((TOP_BAR_HEIGHT * zoom - WINDOW_BUTTON_HEIGHT) / 2)) };
}

/** 제목 막대를 화면 위 막대와 합친 창이다 (macOS 의 본 창과 블루프린트 창). dot 창은 기본 제목 막대를 쓴다. */
const insetWindows = new WeakSet<BrowserWindow>();

/** 앱 화면의 페이지 배율은 늘 100% 이다. 영역 확대는 renderer 가 CSS 로 한다 (#2626). */
function applyZoom(window: BrowserWindow): void {
  if (window.isDestroyed()) return;
  window.webContents.setZoomFactor(1);
  if (insetWindows.has(window)) window.setWindowButtonPosition(windowButtonPosition(window));
}

/** 브라우저 패널의 웹 페이지이다. 페이지 배율은 `browser-page` 값이고, 앱 화면의 배율과 따로이다. */
const browserPages = new Set<WebContents>();

function followPageZoom(contents: WebContents, owner: BrowserWindow): void {
  browserPages.add(contents);
  contents.once("destroyed", () => browserPages.delete(contents));
  contents.on("did-finish-load", () => contents.setZoomFactor(windowState.zooms["browser-page"] ?? 1));
  const stepPage = (direction: ZoomDirection) => {
    if (owner.isDestroyed()) return;
    const page = browsers.forAgent(owner.webContents.id);
    if (page?.visible && page.contents === contents) stepZoom("browser-page", direction, owner.webContents);
  };
  contents.on("zoom-changed", (_event, direction) => stepPage(direction));
  contents.ipc.on(BROWSER_PAGE_WHEEL_ZOOM, (event, direction: unknown) => {
    if (event.senderFrame !== contents.mainFrame) return;
    if (direction === "in" || direction === "out") stepPage(direction);
  });
}

/** `preventDefault` 는 페이지와 앱 메뉴가 그 글쇠를 받지 않게 한다. */
function handlePageKeys(contents: WebContents, owner: BrowserWindow): void {
  contents.on("before-input-event", (event, input) => {
    const action = pageKeyAction(input, process.platform === "darwin");
    if (!action || owner.isDestroyed()) return;
    event.preventDefault();
    if (action !== "close") { browsers.command(owner.webContents.id, action); return; }
    // 패널이 사라지기 전에 앱 화면에 포커스를 준다. 그러지 않으면 다음 글쇠가 갈 곳이 없다.
    owner.webContents.focus();
    owner.webContents.send(IPC_CHANNELS.browserState, { closeRequested: true } satisfies BrowserCloseRequested);
  });
}

/** 한 영역을 한 단계 바꾼다. 저장하고 모든 창에 알린다. 창은 영역 이름과 배율을 잠깐 보인다. */
function stepZoom(scope: ZoomScope, direction: ZoomDirection, source: WebContents | null): void {
  windowState.zooms = stepZoomFactors(windowState.zooms, scope, direction);
  for (const window of BrowserWindow.getAllWindows()) {
    if (scope === "topbar") applyZoom(window);
    window.webContents.send(IPC_CHANNELS.zoomChanged, windowState.zooms, scope, window.webContents === source);
  }
  if (scope === "browser-page") {
    for (const page of browserPages) if (!page.isDestroyed()) page.setZoomFactor(windowState.zooms["browser-page"] ?? 1);
  }
  persistWindowState();
}

/** 메뉴나 단축키의 확대이다. 브라우저 패널의 페이지에 포커스가 있으면 그 페이지를, 아니면 창에 맡긴다. */
/** Electron 의 `reload` 항목처럼 포커스가 있는 페이지를 새로 읽는다. 앱 화면을 새로 읽을 때만 쓰던 글을 묻는다. */
function reloadFromMenu(window: BaseWindow | undefined): void {
  if (!(window instanceof BrowserWindow) || !mainWindows.has(window)) {
    webContents.getFocusedWebContents()?.reload();
    return;
  }
  const id = window.webContents.id;
  if (browsers.hasPageFocus(id)) browsers.command(id, "reload");
  else if (exitGuard.allowReload(window)) window.reload();
}

function zoomFromMenu(window: BaseWindow | undefined, direction: ZoomDirection): void {
  const target = window instanceof BrowserWindow ? window : BrowserWindow.getFocusedWindow();
  if (!target || target.isDestroyed()) return;
  if (browsers.hasPageFocus(target.webContents.id)) {
    stepZoom("browser-page", direction, target.webContents);
    return;
  }
  target.webContents.send(IPC_CHANNELS.zoomCommand, direction);
}

/** 오른쪽 클릭 메뉴이다 (plan 26 C1). 앱 창과 브라우저 패널의 페이지에 건다. */
function installContextMenu(contents: WebContents): void {
  contents.on("context-menu", (_event, params) => {
    const template = contextMenuItems(params).map<MenuItemConstructorOptions>((item) => {
      switch (item.kind) {
        case "separator":
          return { type: "separator" };
        case "suggestion":
          return { label: item.word, click: () => contents.replaceMisspelling(item.word) };
        case "learn":
          return { label: t("main.addToDictionary"), click: () => contents.session.addWordToSpellCheckerDictionary(item.word) };
        case "copyLink":
          return { label: t("main.copyLink"), click: () => clipboard.writeText(item.url) };
        case "copyImage":
          return { label: t("main.copyImage"), click: () => contents.copyImageAt(params.x, params.y) };
        case "edit":
          return { role: item.role, label: item.label, enabled: item.enabled };
      }
    });
    if (template.length > 0) {
      Menu.buildFromTemplate(template).popup({ window: BrowserWindow.fromWebContents(contents) ?? undefined });
    }
  });
}

function repositoryRoot(): string {
  // 개발 중에는 desktop/ 의 부모가 Akra 저장소 루트이다. 패키징 경로는 R8 에서 정한다.
  return resolve(app.getAppPath(), "..");
}

const gatewayLaunchAbort = new AbortController();
let gatewayLaunch: GatewayLaunchContext | undefined;
let gatewayLaunchError: unknown;

function gatewayContext(): GatewayLaunchContext {
  if (gatewayLaunch) return gatewayLaunch;
  throw gatewayLaunchError ?? new Error(t("main.endpointMissing"));
}

function createGatewaySession(contents: WebContents, dotHost?: string): GatewayWindowSession {
  return new GatewayWindowSession({
    owner: contents.id,
    role: dotHost === undefined ? { kind: "main" } : { kind: "dot", host: dotHost },
    resolve: () => {
      const launch = gatewayContext();
      return {
        endpoint: launch.endpoint,
        // An explicit endpoint is externally managed. Named hosts never get this launcher.
        ...(launch.env.AKRA_GATEWAY_ENDPOINT ? {} : { startDaemon: () => startGatewayDaemon(launch) }),
      };
    },
    connect: options => new GatewayConnection(options),
    ...gatewayWindowEvents((channel, ...args) => {
      if (!contents.isDestroyed()) contents.send(channel, ...args);
    }),
    onLocalState: (owner, state, launchFailed) => {
      diagnosticsFor(owner).observe(state);
      if (!launchFailed) {
        issueConfirmations.get(owner)?.invalidate();
        invalidateProviderOperations(owner);
      }
    },
    closeRendererResources,
  });
}

function isAppUrl(url: string, contents: WebContents): boolean {
  const devServer = process.env.ELECTRON_RENDERER_URL;
  if (devServer && url.startsWith(devServer)) {
    return true;
  }
  return url.startsWith("file://") && url.split("#")[0] === contents.getURL().split("#")[0];
}

/**
 * UX 블루프린트 화면을 연다 (`npm run blueprint`). mock 데이터만 쓰는 화면이고 Gateway 에 접속하지 않는다.
 * 블루프린트는 `ready` 를 보내지 않으므로 Gateway 접속과 데몬 시작이 일어나지 않는다.
 */
const BLUEPRINT = process.env.AKRA_DESKTOP_BLUEPRINT === "1";
const RENDERER_PAGE = BLUEPRINT ? "blueprint.html" : "index.html";

/** dot 창이다. 키는 `호스트:dot id` 이다. dot 하나에 창 하나만 둔다. `opener` 는 그 창을 연 본 창이다. */
const dotWindows = new Map<string, { window: BrowserWindow; opener: BrowserWindow | null; draft: string | null }>();

/** 창 사이로 옮기는 쓰던 글이다. 길이는 자르지 않는다: 옮기다가 사용자의 글을 잃지 않는다. */
function dotDraftOf(value: unknown): string {
  return typeof value === "string" ? value : "";
}

/** 이 앱을 켠 동안 사용자가 보내기를 허락한 dot 이다 ("세션 한 번 허용"). 본 창과 dot 창이 함께 쓴다. */
const dotSendAllowed = new Set<string>();

function openDotWindowOf(host: string, dotId: string): BrowserWindow | null {
  const entry = dotWindows.get(`${host}:${dotId}`);
  return entry && !entry.window.isDestroyed() ? entry.window : null;
}

/** dot 하나와의 대화만 보이는 작은 창을 연다 (D-19). 같은 renderer 를 `?dotWindow=` 로 연다. */
function openDotWindow(host: string, dotId: string, opener: BrowserWindow | null, draft: string): boolean {
  const key = `${host}:${dotId}`;
  const existing = openDotWindowOf(host, dotId);
  if (existing) {
    if (existing.isMinimized()) existing.restore();
    existing.focus();
    return false;
  }
  const window = createWindow({ dotWindow: host, dot: dotId });
  // 쓰던 글은 새 창이 한 번 가져간다 (`dotsTakeDraft`).
  dotWindows.set(key, { window, opener, draft });
  window.once("closed", () => dotWindows.delete(key));
  return true;
}

/**
 * dot 창의 대화를 본 창의 옆 칸으로 옮긴다. 그 창을 연 본 창으로 보낸다. 그 창이 닫혔으면 다른 본 창으로 보낸다.
 * 본 창이 없으면 아무것도 하지 않는다: dot 창이 그대로 남는다.
 */
function dockDotWindow(host: string, dotId: string, sender: BrowserWindow | null, draft: string): void {
  const entry = dotWindows.get(`${host}:${dotId}`);
  if (!entry || entry.window !== sender) return;
  const isDotWindow = (candidate: BrowserWindow) => [...dotWindows.values()].some((other) => other.window === candidate);
  const target = entry.opener && !entry.opener.isDestroyed() ? entry.opener : (BrowserWindow.getAllWindows().find((candidate) => !isDotWindow(candidate)) ?? null);
  if (!target) return;
  target.webContents.send(IPC_CHANNELS.dotsDocked, host, dotId, draft);
  if (target.isMinimized()) target.restore();
  target.focus();
  entry.window.close();
}

const WINDOW_STATE_SAVE_DELAY_MS = 400;

/** 열려 있는 본 창이다. dot 창과 블루프린트 창은 넣지 않는다. */
const mainWindows = new Set<BrowserWindow>();
let manualCheck: NodeJS.Timeout | undefined;
function watchManualChat(): void {
  clearTimeout(manualCheck);
  manualCheck = setTimeout(async () => {
    if (closingAgents) return;
    const state = await runtimeRequest({ operation: "status" }).catch(() => undefined);
    if (state?.webManual === true) {
      if (!closingAgents) watchManualChat();
    } else {
      for (const window of mainWindows) {
        if (!window.webContents.isDestroyed()) window.webContents.send(IPC_CHANNELS.delegatedChatManualClosed);
      }
    }
  }, 2_000);
}
const mainRendererPath = join(__dirname, "../renderer/index.html");
const tunnelReceipt = app.isPackaged ? join(process.resourcesPath, "tunnel-runtime.json")
  : process.env.AKRA_DESKTOP_TUNNEL_RECEIPT?.trim();
const managedTunnel = tunnelReceipt
  ? new ManagedTunnelBundle(resolve(tunnelReceipt), join(app.getPath("userData"), "tunnel-runtimes")) : undefined;
let connectingRuntime: Promise<WebRuntimeResponse> | undefined;
function ensureRuntime(): Promise<WebRuntimeResponse> {
  if (closingAgents) return Promise.reject(new Error("Desktop is closing"));
  connectingRuntime ??= connectWebRuntime({
    gateway: gatewayContext(), executable: process.execPath,
    appArgs: app.isPackaged ? [] : [app.getAppPath()],
    desktopData: app.getPath("userData"),
    ...(tunnelReceipt && { tunnelReceipt: resolve(tunnelReceipt) }),
  }).finally(() => { connectingRuntime = undefined; });
  return connectingRuntime;
}
function runtimeRequest(request: object): Promise<WebRuntimeResponse> {
  return requestWebRuntime(gatewayContext(), request);
}
function delegatedChatAllowed(): boolean {
  return delegatedChatEnvironmentAllowed({
    blueprint: BLUEPRINT, hidden: HIDDEN_WINDOWS, rendererUrl: process.env.ELECTRON_RENDERER_URL,
    debugging: app.commandLine.hasSwitch("remote-debugging-port") || app.commandLine.hasSwitch("remote-debugging-pipe"),
    argv: process.argv, execArgv: process.execArgv, nodeOptions: process.env.NODE_OPTIONS,
  });
}
const delegatedChatSettingsPath = join(app.getPath("userData"), "delegated-chat-settings.json");
const delegatedChatController = new DelegatedChatController({
  preference: loadDelegatedChatPreference(delegatedChatSettingsPath, process.env.AKRA_DESKTOP_DELEGATED_CHAT === "1"),
  allowed: delegatedChatAllowed,
  save: enabled => saveDelegatedChatPreference(delegatedChatSettingsPath, enabled),
  start: () => {
    const intent = randomUUID();
    let stopped = false;
    const connection = ensureRuntime();
    const started = connection.then(async () => {
      if (stopped) return;
      const result = await runtimeRequest({ operation: "startWeb", intent });
      if (result.status !== "ok") throw new Error("Web Host did not start");
    });
    // The detached supervisor owns both processes after Desktop quits.
    return { ready: started, close: async () => {
      stopped = true;
      await connection.catch(() => {});
      const result = await runtimeRequest({ operation: "stopWeb", intent });
      if (result.status !== "ok") throw new Error("Web Host did not stop");
    } };
  },
  changed: state => {
    for (const window of mainWindows) {
      try {
        if (!window.webContents.isDestroyed()) window.webContents.send(IPC_CHANNELS.delegatedChatChanged, state);
      } catch { /* A window can close during a broadcast. Other windows still receive the change. */ }
    }
  },
});
function delegatedChatEnabled(): boolean {
  return delegatedChatAllowed() && delegatedChatController.snapshot().active;
}

function isMainFrameAt(event: IpcMainInvokeEvent, url: string): boolean {
  const owner = BrowserWindow.fromWebContents(event.sender);
  const frame = event.senderFrame;
  // 창의 종류는 등록한 창으로 안다. query 는 화면의 언어이고 권한과 관계없다.
  return Boolean(owner && mainWindows.has(owner) && frame && frame === event.sender.mainFrame
    && frame.url.split(/[?#]/, 1)[0] === url);
}

function isDelegatedChatSender(event: IpcMainInvokeEvent): boolean {
  return isMainFrameAt(event, pathToFileURL(mainRendererPath).href);
}

// The read-only monitor also works in the local development shell. The chat driver keeps its stricter gate.
function requireMonitorWindow(event: IpcMainInvokeEvent) {
  if (isDelegatedChatSender(event)) return;
  const server = process.env.ELECTRON_RENDERER_URL;
  if (!app.isPackaged && !BLUEPRINT && server) {
    const page = new URL(server + "/index.html");
    if (["http:", "https:"].includes(page.protocol) && ["127.0.0.1", "localhost", "[::1]"].includes(page.hostname)
        && isMainFrameAt(event, page.href)) return;
  }
  throw new Error(t("main.useDefaultWindow"));
}

/** Login is per PC, so read it without a workspace. Account match still needs the Gateway account. */
async function delegatedChatLogin() {
  if (!delegatedChatEnabled()) return "off" as const;
  const result = await runtimeRequest({ operation: "webAccount" }).catch(() => undefined);
  const readiness = result?.readiness;
  return readiness === "ready" || readiness === "login_required" || readiness === "challenge" ? readiness : "unknown";
}

async function delegationHost() {
  const enabled = delegatedChatEnabled();
  const runtime = enabled ? await runtimeRequest({ operation: "status" }).catch(() => undefined) : undefined;
  // `createDelegatedWebDriver` 와 같은 폴더이다.
  const home = await chatLeaseHome(delegatedChatHome(), join(app.getPath("userData"), "chat-host"));
  return observeDelegation(home, enabled, runtime?.webHostPid);
}

function imageWorkerHome() {
  return resolve(process.env.AKRA_IMAGE_WORKER_HOME || join(delegatedChatHome(), "image-worker"));
}

ipcMain.handle(IPC_CHANNELS.tunnelToolHosts, event => {
  requireMonitorWindow(event);
  const launch = gatewayContext();
  return readChatgptToolHosts(resolveAkraHome(process.platform, launch.env));
});

ipcMain.handle(IPC_CHANNELS.tunnelObserve, async event => {
  requireMonitorWindow(event);
  const home = delegatedChatHome();
  const managed = await managedTunnel?.inspect().catch(() => ({ state: "invalid" as const, bundle: undefined }));
  const [tunnel, chatLogin, delegation] = await Promise.all([
    delegatedTunnelObservation(home, managed?.bundle?.artifactHome), delegatedChatLogin(), delegationHost(),
  ]);
  return { ...tunnel, managedInstall: managed?.state, managedControl: managed?.bundle?.desktopManagedOwnershipVersion === 1,
    chatLogin, delegation, checkedAt: new Date().toISOString() };
});
ipcMain.handle(IPC_CHANNELS.tunnelInstall, async event => {
  requireMonitorWindow(event);
  if (!managedTunnel) throw new Error(t("main.tunnelMissing"));
  await managedTunnel.install().catch(() => { throw new Error(t("main.tunnelInvalid")); });
});
ipcMain.handle(IPC_CHANNELS.tunnelControl, async (event, input: unknown): Promise<TunnelControlResult> => {
  requireMonitorWindow(event);
  const request = parseTunnelControlRequest(input);
  if (!request) return { status: "failed" };
  if (!managedTunnel) return { status: "unavailable" };
  try {
    await ensureRuntime();
    const result = await runtimeRequest({ operation: "tunnelControl", request });
    if (result.status === "ok") return { status: "ok", ...(typeof result.configured === "boolean" && { configured: result.configured }) };
    if (result.status === "unavailable" || result.status === "busy" || result.status === "external") return { status: result.status };
    return { status: "failed" };
  } catch {
    return { status: "unavailable" };
  }
});
ipcMain.handle(IPC_CHANNELS.tunnelImages, event => {
  requireMonitorWindow(event);
  return listTunnelImages(imageWorkerHome());
});
ipcMain.handle(IPC_CHANNELS.tunnelPreview, (event, id: unknown) => {
  requireMonitorWindow(event);
  return previewTunnelImage(imageWorkerHome(), id).catch(() => { throw new Error(t("main.imageResultFailed")); });
});

ipcMain.handle(IPC_CHANNELS.delegatedChatSettings, event => {
  requireMonitorWindow(event);
  return delegatedChatController.snapshot();
});
ipcMain.handle(IPC_CHANNELS.delegatedChatSetEnabled, async (event, enabled: unknown) => {
  requireMonitorWindow(event);
  if (typeof enabled !== "boolean") throw new Error(t("main.delegationInvalid"));
  if (!enabled) return delegatedChatController.setEnabled(false);
  // The development monitor can read settings, but cannot authorize browser automation.
  if (!isDelegatedChatSender(event) || !delegatedChatAllowed()) return delegatedChatController.snapshot();
  const state = delegatedChatController.snapshot();
  if (state.enabled) return delegatedChatController.refresh();
  const owner = BrowserWindow.fromWebContents(event.sender);
  if (!owner) return state;
  const answer = await dialog.showMessageBox(owner, {
    type: "warning", title: t("main.delegationTitle"), message: t("main.delegationAsk"),
    detail: t("main.delegationDetail"),
    buttons: [t("common.cancel"), t("common.turnOn")], defaultId: 0, cancelId: 0, noLink: true,
  });
  if (answer.response !== 1 || owner.isDestroyed() || !isDelegatedChatSender(event) || !delegatedChatAllowed()) {
    return delegatedChatController.snapshot();
  }
  return delegatedChatController.setEnabled(true, state.revision);
});
ipcMain.handle(IPC_CHANNELS.delegatedChatEnabled, (event) => isDelegatedChatSender(event) && delegatedChatEnabled());
ipcMain.handle(IPC_CHANNELS.delegatedChatOpen, async (event, url: unknown) => {
  if (!isDelegatedChatSender(event) || !delegatedChatEnabled()) return false;
  if (url !== undefined && (typeof url !== "string" || !CHAT_CONVERSATION.test(url))) return false;
  try {
    const result = await runtimeRequest({ operation: "webManual", conversationUrl: url });
    if (result.status !== "ok" && result.status !== "document_preserved") return false;
    // The preserved document is also in manual mode and must be watched.
    watchManualChat();
    return result.status === "ok";
  } catch {
    return false;
  }
});

/** `dotQuery` 가 있으면 dot 창이다: 작고, renderer 가 그 dot 의 대화만 그린다. */
function createWindow(dotQuery?: { dotWindow: string; dot: string }): BrowserWindow {
  // 본 창은 지난번의 자리에 연다 (plan 26 W1). 본 창이 이미 있으면 겹치지 않게 기본 자리에 연다.
  const restores = !dotQuery && !BLUEPRINT && mainWindows.size === 0;
  const restored = restores ? visibleBounds(windowState.bounds, screen.getAllDisplays().map((display) => display.workArea)) : null;
  // 창 제목 막대를 화면 위 막대와 합친다 (macOS, plan 26 W2). dot 창은 위 막대가 없어서 기본 제목 막대를 쓴다.
  const inset = !dotQuery && process.platform === "darwin";
  const window = new BrowserWindow({
    width: dotQuery ? 440 : BLUEPRINT ? 1440 : 1200,
    height: dotQuery ? 680 : BLUEPRINT ? 900 : 800,
    ...(restored ?? {}),
    ...(dotQuery ? { minWidth: 340, minHeight: 420 } : { minWidth: 800, minHeight: 600 }),
    title: BLUEPRINT ? "Akra ADE Blueprint" : "Akra ADE",
    show: false,
    ...(inset ? { titleBarStyle: "hiddenInset" as const, trafficLightPosition: windowButtonPosition(null) } : {}),
    webPreferences: {
      preload: join(__dirname, "../preload/index.js"),
      sandbox: true,
      contextIsolation: true,
      nodeIntegration: false,
      backgroundThrottling: !HIDDEN_WINDOWS,
    },
  });
  const contents = window.webContents;
  if (inset) insetWindows.add(window);
  if (!dotQuery && !BLUEPRINT) {
    mainWindows.add(window);
    // `maximize()` 는 창을 보이게 한다. 그래서 숨긴 창에는 쓰지 않고, 화면을 그린 뒤에 한다.
    if (restored && windowState.maximized && !HIDDEN_WINDOWS) window.once("ready-to-show", () => window.maximize());
    // 마지막으로 옮기거나 닫은 본 창의 자리를 다음 실행에 쓴다. 옮기는 동안에는 멈춘 뒤에 한 번만 쓴다.
    const remember = () => {
      if (window.isDestroyed()) return;
      windowState.bounds = window.getNormalBounds();
      windowState.maximized = window.isMaximized();
      persistWindowState();
    };
    let rememberTimer: NodeJS.Timeout | undefined;
    const rememberSoon = () => {
      clearTimeout(rememberTimer);
      rememberTimer = setTimeout(remember, WINDOW_STATE_SAVE_DELAY_MS);
    };
    window.on("resize", rememberSoon);
    window.on("move", rememberSoon);
    window.on("close", () => {
      clearTimeout(rememberTimer);
      remember();
    });
    window.once("closed", () => {
      mainWindows.delete(window);
      reportAttention(window, mainWindows, null, 0);
      if (BrowserWindow.getAllWindows().length === 0 && process.platform !== "darwin") app.quit();
    });
  }
  // 페이지를 읽을 때마다 배율을 100% 로 둔다. 옛 판이 같은 출처에 남긴 배율을 따르지 않는다.
  contents.on("did-finish-load", () => applyZoom(window));
  installContextMenu(contents);

  // 앱 화면 밖으로 이동하지 않는다. http(s) 링크는 기본 브라우저로 연다.
  contents.on("will-navigate", (event, url) => {
    if (!isAppUrl(url, contents)) {
      event.preventDefault();
    }
  });
  contents.setWindowOpenHandler(({ url }) => {
    if (url.startsWith("https://") || url.startsWith("http://")) {
      void shell.openExternal(url);
    }
    return { action: "deny" };
  });
  // Only real app windows get a transport. The separate Dot window only owns its named host.
  const contentsId = contents.id;
  const gatewaySession = BLUEPRINT ? undefined : createGatewaySession(contents, dotQuery?.dotWindow);
  if (gatewaySession) {
    const devServer = process.env.ELECTRON_RENDERER_URL;
    const rendererUrl = devServer ? new URL(devServer + "/" + RENDERER_PAGE).href : pathToFileURL(mainRendererPath).href;
    gatewaySessions.set(contents, { session: gatewaySession, rendererUrl });
  }
  window.on("sheet-begin", () => desktopAgentPairing.setSheet(contentsId, true));
  window.on("sheet-end", () => desktopAgentPairing.setSheet(contentsId, false));
  window.on("hide", () => {
    desktopAgentPairing.stop(contentsId);
    vaultRestores.lockOpenedBy(contentsId, "window_hidden");
  });
  window.on("minimize", () => desktopAgentPairing.stop(contentsId));
  window.on("close", event => {
    if (!closingAgents && !exitGuard.allow([window], false)) {
      event.preventDefault();
      return;
    }
    desktopAgentPairing.updateScope(contentsId, null);
    diagnostics.get(contentsId)?.invalidate();
    issueConfirmations.get(contentsId)?.invalidate();
    vaultRestores.lockOpenedBy(contentsId, "window_closed");
    invalidateProviderOperations(contentsId);
  });
  contents.on("did-start-navigation", (_event, _url, isInPlace, isMainFrame) => {
    if (isMainFrame && !isInPlace) {
      desktopAgentPairing.updateScope(contentsId, null);
      diagnostics.get(contentsId)?.invalidate();
      issueConfirmations.get(contentsId)?.invalidate();
      vaultRestores.lockOpenedBy(contentsId, "renderer_changed");
      invalidateProviderOperations(contentsId);
    }
  });
  // A committed top-level navigation replaces the renderer; an in-page change or canceled navigation does not.
  contents.on("did-frame-navigate", (_event, _url, _code, _status, isMainFrame) => {
    if (isMainFrame) gatewaySession?.documentCommitted();
  });
  contents.once("destroyed", () => {
    desktopAgentPairing.setSheet(contentsId, false);
    desktopAgentPairing.updateScope(contentsId, null);
    diagnostics.get(contentsId)?.invalidate();
    diagnostics.delete(contentsId);
    gatewaySessions.delete(contents);
    if (gatewaySession) gatewaySession.dispose();
    else closeRendererResources(contentsId);
  });
  // A crashed renderer never sends ready again. Retire its transports and native resources.
  contents.on("render-process-gone", () => {
    desktopAgentPairing.updateScope(contentsId, null);
    if (mainWindows.has(window)) reportAttention(window, mainWindows, null, 0);
    diagnostics.get(contentsId)?.invalidate();
    if (gatewaySession) gatewaySession.retireDocument();
    else closeRendererResources(contentsId);
  });
  if (!HIDDEN_WINDOWS) {
    window.once("ready-to-show", () => window.show());
  }

  const devServer = process.env.ELECTRON_RENDERER_URL;
  const query = { ...dotQuery, language: language() };
  if (devServer) {
    void window.loadURL(`${devServer}/${RENDERER_PAGE}?${new URLSearchParams(query).toString()}`);
  } else {
    void window.loadFile(join(__dirname, "../renderer", RENDERER_PAGE), { query });
  }
  return window;
}

/** Renderer reinitialization does not destroy WebContents: native PTYs and browser
 * views must be released by owner before attaching the replacement renderer. */
function closeRendererResources(contentsId: number): void {
  vaultRestores.lockOpenedBy(contentsId, "renderer_changed");
  invalidateProviderOperations(contentsId);
  issueConfirmations.get(contentsId)?.invalidate();
  issueConfirmations.delete(contentsId);
  terminals.closeAllOf(contentsId);
  browsers.close(contentsId);
  // UI 묶음만 가진 등록은 브라우저 보기가 없어도 이 창이 가진다.
  agentUi.dropOwner(contentsId);
  void browserAgents.releaseOwner(contentsId);
  queuedByWindow.delete(contentsId);
  unsavedWindows.delete(contentsId);
  workingWindows.delete(contentsId);
  elsewhereWindows.delete(contentsId);
  updateKeepAwake();
}

registerGatewayWindowIpc<IpcMainEvent>(
  (channel, handler) => ipcMain.on(channel, handler),
  ({ sender, senderFrame }) => {
    const owned = gatewaySessions.get(sender);
    if (!owned || !isGatewayWindowSender(sender, senderFrame, owned.rendererUrl)) return undefined;
    return owned.session;
  },
);

// 새 창의 생성과 단축키는 기존 앱 메뉴가 맡는다. renderer 요청마다 같은 항목을 한 번만 누른다.
ipcMain.on(IPC_CHANNELS.newWindow, event => {
  const owner = BrowserWindow.fromWebContents(event.sender);
  const owned = gatewaySessions.get(event.sender);
  if (!owner || !mainWindows.has(owner) || !owned ||
      !isGatewayWindowSender(event.sender, event.senderFrame, owned.rendererUrl)) return;
  Menu.getApplicationMenu()?.getMenuItemById("new-window")?.click();
});

/** 창 여럿이 눌러도 한 번만 다시 시작한다. */
let gatewayRestarting: Promise<GatewayRestart> | undefined;
ipcMain.handle(IPC_CHANNELS.gatewayRestart, (): Promise<GatewayRestart> => {
  const launch = gatewayContext();
  // 주소를 따로 받은 앱은 그 Gateway 를 띄우지 않았다. 끄면 다시 띄울 수 없다.
  if (launch.env.AKRA_GATEWAY_ENDPOINT) return Promise.resolve("external");
  return gatewayRestarting ??= restartGateway(
    BrowserWindow.getAllWindows().flatMap(window => gatewaySessions.get(window.webContents)?.session ?? []),
    () => stopGateway(launch), () => startGatewayDaemon(launch),
  ).finally(() => { gatewayRestarting = undefined; });
});

ipcMain.handle(IPC_CHANNELS.gitRoots, (_event, paths: unknown) => gitRoots(paths));
ipcMain.handle(IPC_CHANNELS.realFolders, (_event, folders: unknown) => realFolders(folders));
ipcMain.handle(IPC_CHANNELS.gitStatus, (_event, cwd: unknown, localOnly: unknown) => readGitStatus(cwd, localOnly === true));
ipcMain.handle(IPC_CHANNELS.gitDiffContext, (_event, cwd: unknown, request: unknown) => readGitDiffContext(cwd, request));
ipcMain.handle(IPC_CHANNELS.gitCommitPictures, (_event, cwd: unknown, sha: unknown, before: unknown, after: unknown) => readCommitPictures(cwd, sha, before, after));
ipcMain.handle(IPC_CHANNELS.gitPictures, (_event, cwd: unknown, snapshotId: unknown) => readGitPictures(cwd, snapshotId));
ipcMain.handle(IPC_CHANNELS.gitChangedText, (_event, cwd: unknown, source: unknown) => readGitChangedText(cwd, source));
ipcMain.handle(IPC_CHANNELS.gitFileDiff, (_event, cwd: unknown, path: unknown, untracked: unknown, source: unknown, localOnly: unknown) =>
  readGitFileDiff(cwd, path, untracked, source, localOnly === true),
);
ipcMain.handle(IPC_CHANNELS.gitBranchSummary, (_event, cwd: unknown, fresh: unknown, localOnly: unknown) =>
  readBranchSummary(cwd, fresh, undefined, localOnly === true));
ipcMain.handle(IPC_CHANNELS.gitCommitDiff, (_event, cwd: unknown, sha: unknown) => readCommitDiff(cwd, sha));
const CANCELLED = { ok: false as const, message: t("main.cancelled"), cancelled: true };

/** 사용자에게 확인 창을 띄운다. 실행 버튼을 눌렀을 때만 true 이다. 기본 버튼은 취소이다. */
async function confirmAction(sender: WebContents, type: "warning" | "question", message: string, detail: string, action: string): Promise<boolean> {
  const window = BrowserWindow.fromWebContents(sender);
  const options = { type, message, detail, buttons: [action, t("common.cancel")], defaultId: 1, cancelId: 1 };
  const answer = window ? await dialog.showMessageBox(window, options) : await dialog.showMessageBox(options);
  return answer.response === 0;
}

// 변경 버리기는 되돌릴 수 없다. 확인은 main 이 한다. renderer 가 확인을 건너뛸 수 없다.
// main 이 git 에서 읽은 상태로 먼저 확인한다. 거절할 요청에는 확인 창을 띄우지 않고, 창에는 실제로 바뀌는 경로를 보여 준다.
ipcMain.handle(IPC_CHANNELS.gitFileAction, async (event, cwd: unknown, action: unknown, path: unknown) => {
  const planned = await planGitFileAction(cwd, action, path);
  if (!planned.ok) return planned;
  if (action === "discard") {
    const restored = planned.plan.originalPath ? `\n${t("main.discardRestores", { path: planned.plan.originalPath })}` : "";
    const detail = t("main.discardFileDetail", { path: planned.plan.path, restored });
    if (!(await confirmAction(event.sender, "warning", t("main.askDiscardFile"), detail, t("main.discardChanges")))) return CANCELLED;
  }
  return executeGitFilePlan(planned.plan);
});
// 부분 버리기도 main 이 확인한다. renderer 는 patch 대신 읽을 때 받은 식별자만 보낸다.
ipcMain.handle(IPC_CHANNELS.gitHunks, (_event, cwd: unknown, path: unknown) => readGitHunks(cwd, path));
ipcMain.handle(IPC_CHANNELS.gitHunkAction, async (event, cwd: unknown, action: unknown, path: unknown, hunkId: unknown) => {
  const planned = await planGitHunkAction(cwd, action, path, hunkId);
  if (!planned.ok) return planned;
  if (planned.plan.action === "discard") {
    const detail = t("main.discardPartDetail", { path: planned.plan.path });
    if (!(await confirmAction(event.sender, "warning", t("main.askDiscardPart"), detail, t("main.discardChanges")))) return CANCELLED;
  }
  return executeGitHunkPlan(planned.plan);
});

// push 와 PR 만들기는 저장소 밖에 쓴다. main 이 확인하고, 창에 어디에 무엇을 쓰는지 보여 준다.
ipcMain.handle(IPC_CHANNELS.gitOperator, (event, cwd:unknown, action:unknown, branch:unknown) => {
  const window = BrowserWindow.fromWebContents(event.sender);
  const frame = event.senderFrame;
  if (!window || !mainWindows.has(window) || !frame || frame !== event.sender.mainFrame || !isAppUrl(frame.url,event.sender)) throw new Error(t("main.askMainWindow"));
  return gitOperator(event,gatewayContext(),{cwd,action,branch});
});
ipcMain.handle(IPC_CHANNELS.gitStageAll, (_event, cwd: unknown, stage: unknown) => stageAll(cwd, stage));
ipcMain.handle(IPC_CHANNELS.gitCommit, (_event, cwd: unknown, message: unknown, stagedId: unknown) => commitStaged(cwd, message, stagedId));
ipcMain.handle(IPC_CHANNELS.gitPush, async (event, cwd: unknown) => {
  const planned = await planPush(cwd);
  if (!planned.ok) return planned;
  const { branch, remoteUrl, observedRemoteCommit } = planned.plan;
  const detail = t("main.pushDetail", { branch, remote: remoteUrl, commit: observedRemoteCommit ?? t("main.notSeen") });
  if (!(await confirmAction(event.sender, "question", t("main.askPush"), detail, "push"))) return CANCELLED;
  return executePush(planned.plan);
});
ipcMain.handle(IPC_CHANNELS.gitFetch, (_event, cwd: unknown) => fetchOrigin(cwd));
ipcMain.handle(IPC_CHANNELS.gitFetchedAt, (_event, cwd: unknown) => readFetchedAt(cwd));
ipcMain.handle(IPC_CHANNELS.gitFastForward, (_event, cwd: unknown, target: unknown) => fastForward(cwd, target));
ipcMain.handle(IPC_CHANNELS.gitNewBranch, (_event, cwd: unknown, target: unknown) => moveToNewBranch(cwd, target));
ipcMain.handle(IPC_CHANNELS.gitReturnToBase, (_event, cwd: unknown, target: unknown) => returnToBase(cwd, target));
ipcMain.handle(IPC_CHANNELS.gitMergedBranches, (_event, cwd: unknown) => readMergedBranches(cwd));
ipcMain.handle(IPC_CHANNELS.gitDeleteBranches, (_event, cwd: unknown, branches: unknown) => deleteMergedBranches(cwd, branches));
ipcMain.handle(IPC_CHANNELS.gitCreatePullRequest, async (event, cwd: unknown, draft: unknown) => {
  const planned = await planPullRequest(cwd, draft);
  if (!planned.ok) return planned;
  const { repository, branch, base, title, login } = planned.plan;
  const detail = t("main.pullRequestDetail", { repository, branch, base, title, login, draft: planned.plan.draft ? `\n${t("main.pullRequestDraft")}` : "" });
  if (!(await confirmAction(event.sender, "question", t("main.askPullRequestCreate"), detail, t("main.createPullRequest")))) return CANCELLED;
  return executePullRequest(planned.plan);
});
// `shell.openPath` 는 쓰지 않는다. Windows 에서 `.js`, `.bat` 같은 파일을 실행한다. 에이전트가 만든 파일일 수 있다.
ipcMain.handle(IPC_CHANNELS.storageReveal, (_event, request: unknown) => revealStoragePath(request, path => shell.showItemInFolder(path)));
ipcMain.handle(IPC_CHANNELS.gitOpenFile, async (_event, cwd: unknown, path: unknown) => {
  await openInEditor(await resolveGitFile(cwd, path));
});
ipcMain.handle(IPC_CHANNELS.openAnswerFile, async (_event, folder: unknown, path: unknown, line: unknown) => {
  const file = await resolveAnswerFile(folder, path, line);
  if (file.opens === "editor") await openInEditor(file.target, file.line);
  else if (file.opens === "browser") await shell.openExternal(pathToFileURL(file.target).href);
  else shell.showItemInFolder(file.target);
});
ipcMain.handle(IPC_CHANNELS.findAnswerFiles, (_event, folder: unknown, names: unknown) => findAnswerFiles(folder, names));
ipcMain.handle(IPC_CHANNELS.readAnswerImage, (_event, folder: unknown, path: unknown) => readAnswerImage(folder, path));
ipcMain.handle(IPC_CHANNELS.readAnswerDocument, (_event, folder: unknown, path: unknown) => readAnswerDocument(folder, path));
ipcMain.handle(IPC_CHANNELS.answerMediaUrl, (_event, folder: unknown, path: unknown) => answerMediaUrl(folder, path));
// 앱 창의 세션에만 있다. 브라우저 패널의 페이지는 다른 세션을 쓴다.
protocol.registerSchemesAsPrivileged([{ scheme: MEDIA_SCHEME, privileges: { standard: true, secure: true, stream: true } }]);
void app.whenReady().then(() => protocol.handle(MEDIA_SCHEME, serveAnswerMedia));
// Chromium 은 `localStorage` 의 바뀐 값을 1분에 한 번만 디스크에 쓴다. 앱이 갑자기 끝나면 그동안의 초안, 고정, 읽지 않음 표시를
// 잃는다. 쓸 것이 없으면 이 호출은 아무 일도 하지 않는다.
void app.whenReady().then(() => setInterval(() => session.defaultSession.flushStorageData(), 5_000));
// 숨긴 창은 시험이다. 사용자의 화면에 진짜 알림을 띄우지 않는다. 다른 권한은 기본값(허용)과 같다.
if (HIDDEN_WINDOWS) void app.whenReady().then(() => session.defaultSession.setPermissionCheckHandler((_contents, permission) => permission !== "notifications"));

/** 처리기가 없으면 OS 가 앱 선택 창을 띄우고 `openExternal` 은 성공으로 끝난다. 그래서 등록한 주소만 쓴다. 시험은 이 PC 의 JetBrains 를 찾지 않는다. */
async function findEditors(): Promise<FoundEditor[]> {
  return [...findByAddress((address) => app.getApplicationNameForProtocol(address) !== ""),
    ...(HIDDEN_WINDOWS ? [] : await findJetBrains(await programFolders(process.platform, process.env), process.platform))];
}
ipcMain.handle(IPC_CHANNELS.settingsEditors, async () => (await findEditors()).map(({ id, name }) => ({ id, name })));

async function openInEditor(target: string, line?: number): Promise<void> {
  const editor = chosenEditor(await findEditors(), appSettings.editor);
  if (!editor) return shell.showItemInFolder(target);
  await openWith(editor, target, line, (url) => shell.openExternal(url)).catch(() => shell.showItemInFolder(target));
}


/** 앱 소유 창의 요청과 native 확인만 중계한다. main과 renderer는 프로토콜/증거를 받지 않는다. */
function issueConfirmationOf(event: IpcMainInvokeEvent): IssueConfirmationService {
  const window = BrowserWindow.fromWebContents(event.sender);
  const frame = event.senderFrame;
  if (!window || !mainWindows.has(window) || !frame || frame !== event.sender.mainFrame || !isAppUrl(frame.url, event.sender)) {
    throw new Error(t("main.confirmNoWindow"));
  }
  let service = issueConfirmations.get(event.sender.id);
  if (!service) {
    const launch = gatewayContext();
    service = new IssueConfirmationService({
      process: () => utilityProcess.fork(join(__dirname, "issueConfirmation.js"), [], {
        serviceName: "Akra issue confirmation", stdio: "ignore", env: launch.env, cwd: launch.cwd,
      }),
      endpoint: () => launch.endpoint,
      executable: () => launch.executable,
      ownerAlive: () => !window.isDestroyed() && !event.sender.isDestroyed() && event.sender.mainFrame === frame && mainWindows.has(window),
      confirm: async (display, signal) => {
        if (signal.aborted || window.isDestroyed()) return false;
        const answer = await dialog.showMessageBox(window, {
          type: "question",
          message: display.message,
          detail: display.detail,
          buttons: [display.confirm_label, t("common.cancel")],
          defaultId: 1,
          cancelId: 1,
          noLink: true,
          signal,
        });
        return !signal.aborted && answer.response === 0;
      },
    }, issueConfirmationQueue);
    issueConfirmations.set(event.sender.id, service);
  }
  return service;
}

ipcMain.handle(IPC_CHANNELS.confirmIssueDecision, (event, request: unknown) => issueConfirmationOf(event).confirmDecision(request));
ipcMain.handle(IPC_CHANNELS.confirmIssueAutomationMode, (event, request: unknown) => issueConfirmationOf(event).confirmMode(request));
ipcMain.handle(IPC_CHANNELS.confirmIssueAutonomy, (event, request: unknown) => issueConfirmationOf(event).confirmAutonomy(request));
ipcMain.handle(IPC_CHANNELS.confirmIssueBindingResume, (event, request: unknown) => issueConfirmationOf(event).confirmBindingResume(request));
ipcMain.handle(IPC_CHANNELS.confirmIssueCommentRequest, (event, request: unknown) => issueConfirmationOf(event).confirmCommentRequest(request));
ipcMain.handle(IPC_CHANNELS.confirmTaskCriterionWaiver, (event, request: unknown) => issueConfirmationOf(event).confirmCriterionWaiver(request));

ipcMain.handle(IPC_CHANNELS.issueAutomationPolicyOpenFile, async (event, request: unknown) => {
  if (!BrowserWindow.fromWebContents(event.sender) || event.senderFrame !== event.sender.mainFrame) {
    throw new Error(t("main.policyRefused"));
  }
  await openIssueAutomationPolicyFile(request, {
    platform: process.platform,
    environment: process.env,
    lstat,
    openEditor: async (path, exists) => {
      const editor = chosenEditor(await findEditors(), appSettings.editor);
      // JetBrains 는 없는 파일을 열지 못한다.
      if (!editor || (editor.executable && !exists)) return false;
      await openWith(editor, path, undefined, (url) => shell.openExternal(url));
      return true;
    },
    showItemInFolder: (path) => shell.showItemInFolder(path),
  });
});

ipcMain.handle(IPC_CHANNELS.terminalOpen, (event, request: unknown) => terminals.open(event.sender, request as TerminalOpenRequest));
ipcMain.on(IPC_CHANNELS.terminalWrite, (event, id: unknown, data: unknown) => terminals.write(event.sender.id, id, data));
ipcMain.on(IPC_CHANNELS.terminalResize, (event, id: unknown, cols: unknown, rows: unknown) =>
  terminals.resize(event.sender.id, id, cols, rows),
);
ipcMain.on(IPC_CHANNELS.terminalClose, (event, id: unknown) => terminals.close(event.sender.id, id));

ipcMain.handle(IPC_CHANNELS.browserShow, (event, profileId: unknown, bounds: unknown, url: unknown) => {
  const window = BrowserWindow.fromWebContents(event.sender);
  if (!window || typeof profileId !== "string") throw new Error(t("main.browserFailed"));
  return browsers.show(event.sender.id, window, profileId, bounds as BrowserBounds, typeof url === "string" ? url : null);
});
ipcMain.on(IPC_CHANNELS.browserBounds, (event, bounds: unknown) => browsers.setBounds(event.sender.id, bounds as BrowserBounds));
ipcMain.on(IPC_CHANNELS.browserHide, (event) => browsers.hide(event.sender.id));
ipcMain.handle(IPC_CHANNELS.browserNavigate, (event, input: unknown) => {
  browserAgents.pause(event.sender.id, "user_navigation");
  return browsers.navigate(event.sender.id, input);
});
ipcMain.on(IPC_CHANNELS.browserCommand, (event, command: unknown) => {
  browserAgents.pause(event.sender.id, "user_navigation");
  browsers.command(event.sender.id, command);
});
ipcMain.handle(IPC_CHANNELS.browserLoadSettings, () => loadSettings(browserSettingsPath()));
ipcMain.handle(IPC_CHANNELS.browserSaveSettings, (_event, settings: unknown) => saveSettings(browserSettingsPath(), settings));
ipcMain.handle(IPC_CHANNELS.browserRemoveProfile, async (_event, profileId: unknown) => {
  const next = async () => withoutProfile(await loadSettings(browserSettingsPath()), profileId);
  await next(); // 지울 수 없는 프로필이면 페이지를 닫기 전에 거절한다.
  try {
    await browsers.closeProfile(profileId as string);
    // 같은 이름으로 다시 만든 프로필은 같은 저장소를 쓴다. 전의 로그인이 돌아오지 않게 지운다. 실패하면 프로필이 목록에 남아 다시 지울 수 있다.
    await session.fromPartition(profilePartition(profileId as string)).clearData();
    // 지우는 동안 다른 창이 저장한 것을 덮지 않게 다시 읽는다.
    await saveSettings(browserSettingsPath(), await next());
  } finally {
    // 메뉴가 열린 창에는 보기가 없을 수 있으므로 모든 창에 알린다. 실패해도 화면이 보기를 다시 열게 한다.
    const changed: BrowserSettingsChanged = { settingsChanged: true };
    for (const window of mainWindows) if (!window.isDestroyed()) window.webContents.send(IPC_CHANNELS.browserState, changed);
  }
});

function browserAgentOwner(event: IpcMainInvokeEvent): number {
  if (!BrowserWindow.fromWebContents(event.sender) || event.senderFrame !== event.sender.mainFrame) throw new Error(t("main.browserControlRefused"));
  return event.sender.id;
}
function browserIdentifier(value: unknown): string {
  if (typeof value !== "string" || !value.trim() || value.length > 256) throw new Error(t("main.browserIdInvalid"));
  return value;
}
ipcMain.handle(IPC_CHANNELS.browserAgentPrepare, (event, bundles: unknown) => {
  if (bundles !== undefined && (!Array.isArray(bundles) || bundles.length > 2)) throw new Error(t("main.toolSetInvalid"));
  return browserAgents.prepare(browserAgentOwner(event), bundles as ToolBundle[] | undefined);
});
ipcMain.handle(IPC_CHANNELS.browserAgentClaimUi, async (event, thread: unknown) => {
  const owner = browserAgentOwner(event);
  const threadId = browserIdentifier(thread);
  if (!appSettings.agentUi) return null;
  const claim = await browserAgents.claimUi(owner, threadId);
  if (claim && !appSettings.agentUi) {
    await browserAgents.releaseUiClaim(owner, claim.claimId);
    return null;
  }
  return claim;
});
ipcMain.handle(IPC_CHANNELS.browserAgentCommitUiClaim, (event, id: unknown) =>
  browserAgents.commitUiClaim(browserAgentOwner(event), browserIdentifier(id)));
ipcMain.handle(IPC_CHANNELS.browserAgentReleaseUiClaim, (event, id: unknown) =>
  browserAgents.releaseUiClaim(browserAgentOwner(event), browserIdentifier(id)));
const agentAnswerClaims = new AgentAnswerClaims();
ipcMain.handle(IPC_CHANNELS.agentUiClaimReply, (event, thread: unknown, target: unknown) =>
  agentAnswerClaims.claim(browserAgentOwner(event), browserIdentifier(thread), target));
ipcMain.handle(IPC_CHANNELS.agentUiFinishReply, (event, token: unknown, dispatched: unknown) =>
  agentAnswerClaims.finish(browserAgentOwner(event), token, dispatched));
ipcMain.on(IPC_CHANNELS.desktopAgentScope, (event, scope: unknown) => {
  const window = BrowserWindow.fromWebContents(event.sender);
  if (!window || !mainWindows.has(window) || event.senderFrame !== event.sender.mainFrame ||
    !isAppUrl(event.sender.getURL(), event.sender)) return;
  if (scope === null || typeof scope === "string" && scope.length <= 16_384) {
    desktopAgentPairing.updateScope(event.sender.id, scope);
  }
});
ipcMain.on(IPC_CHANNELS.desktopAgentAnswer, (event, id: unknown, answer: unknown) => {
  if (event.senderFrame === event.sender.mainFrame && isAppUrl(event.sender.getURL(), event.sender)) {
    desktopAgentPairing.answer(event.sender.id, id, answer);
  }
});
ipcMain.on(IPC_CHANNELS.agentUiAnswer, (event, callId: unknown, answer: unknown) => {
  if (event.senderFrame === event.sender.mainFrame) agentUi.answer(event.sender.id, callId, answer);
});
ipcMain.on(IPC_CHANNELS.agentUiTurn, (event, thread: unknown, turn: unknown) => {
  if (event.senderFrame !== event.sender.mainFrame || typeof thread !== "string" || typeof turn !== "string") return;
  if (thread.trim() && thread.length <= 256 && turn.trim() && turn.length <= 256) browserAgents.uiTurn(thread, turn);
});
ipcMain.handle(IPC_CHANNELS.agentUiThreadState, (event, thread: unknown) => {
  browserAgentOwner(event);
  return browserAgents.uiState(browserIdentifier(thread));
});
ipcMain.handle(IPC_CHANNELS.agentUiSetEnabled, (event, thread: unknown, enabled: unknown) => {
  browserAgentOwner(event);
  if (typeof enabled !== "boolean") throw new Error(t("main.screenValueInvalid"));
  return browserAgents.setUiEnabled(browserIdentifier(thread), enabled);
});
ipcMain.handle(IPC_CHANNELS.browserAgentBind, (event, id: unknown, thread: unknown) => browserAgents.bind(browserAgentOwner(event), browserIdentifier(id), browserIdentifier(thread)));
ipcMain.handle(IPC_CHANNELS.browserAgentRelease, (event, id: unknown) => browserAgents.release(browserAgentOwner(event), browserIdentifier(id)));
ipcMain.handle(IPC_CHANNELS.browserAgentActiveThread, (event, thread: unknown) => browserAgents.setActiveThread(browserAgentOwner(event), thread === null ? null : browserIdentifier(thread)));
ipcMain.handle(IPC_CHANNELS.browserAgentPause, (event) => browserAgents.pause(browserAgentOwner(event)));
ipcMain.handle(IPC_CHANNELS.browserAgentResume, (event) => browserAgents.resume(browserAgentOwner(event)));
ipcMain.handle(IPC_CHANNELS.browserAgentStatus, (event) => browserAgents.status(browserAgentOwner(event)));

ipcMain.handle(IPC_CHANNELS.githubSummary, () => readGitHubSummary());
ipcMain.handle(IPC_CHANNELS.githubReviewPrompt, (_event, url: unknown, cwd: unknown) => readReviewPrompt(url, cwd));
ipcMain.handle(IPC_CHANNELS.githubFailedChecks, (event, prUrl: unknown, headOid: unknown) => {
  requireProviderSender(event);
  return readFailedChecks(prUrl, headOid);
});
ipcMain.handle(IPC_CHANNELS.githubCheckExcerpt, (event, prUrl: unknown, headOid: unknown, checkId: unknown) => {
  requireProviderSender(event);
  return readCheckExcerpt(prUrl, headOid, checkId);
});
ipcMain.handle(IPC_CHANNELS.githubReviewComments, (event, prUrl: unknown, headOid: unknown) => {
  requireProviderSender(event);
  return readReviewComments(prUrl, headOid);
});
ipcMain.handle(IPC_CHANNELS.githubProject, (_event, project: unknown) => readProject(project));
ipcMain.handle(IPC_CHANNELS.githubRepository, (_event, cwd: unknown) => readGitHubRepository(cwd));
function requireProviderSender(event: IpcMainInvokeEvent): number {
  if (!BrowserWindow.fromWebContents(event.sender) || event.senderFrame !== event.sender.mainFrame ||
    !gatewaySessions.get(event.sender)?.session.hasLocalConnection()) throw new Error(t("main.connectNoWindow"));
  return event.sender.id;
}
async function providerAction<T>(event: IpcMainInvokeEvent, work: (signal: AbortSignal) => Promise<T>): Promise<T> {
  const owner = requireProviderSender(event);
  const controller = new AbortController();
  const operations = providerOperations.get(owner) ?? new Set<AbortController>();
  providerOperations.set(owner, operations);
  operations.add(controller);
  try { return await work(controller.signal); }
  finally { operations.delete(controller); if (operations.size === 0 && providerOperations.get(owner) === operations) providerOperations.delete(owner); }
}
ipcMain.handle(IPC_CHANNELS.providerLegacyStatus, (event, provider: unknown) => {
  requireProviderSender(event);
  return providerCredentials.legacyStatus(provider);
});
ipcMain.handle(IPC_CHANNELS.providerMigrateLegacy, (event, request: unknown) =>
  providerAction(event, signal => providerCredentials.migrateLegacy(request, signal)));
ipcMain.handle(IPC_CHANNELS.providerPrepareDisconnect, (event, request: unknown) =>
  providerAction(event, signal => providerCredentials.prepareLegacyDisconnect(request, signal)));
ipcMain.handle(IPC_CHANNELS.providerCleanupLegacy, (event, request: unknown) =>
  providerAction(event, signal => providerCredentials.cleanupLegacy(request, signal)));
ipcMain.handle(IPC_CHANNELS.providerOpenExternal, (event, request: unknown) =>
  providerAction(event, signal => providerCredentials.openExternal(request, signal)));
// 스킬 파일은 main 만 쓴다 (#2383). 적용과 롤백은 main 이 경로와 커밋을 보여 주고 확인한다. renderer 가 확인을 건너뛸 수 없다.
function requireSkillSender(event: IpcMainInvokeEvent): void {
  if (!BrowserWindow.fromWebContents(event.sender) || event.senderFrame !== event.sender.mainFrame) throw new Error(t("main.skillsNoWindow"));
}
ipcMain.handle(IPC_CHANNELS.skillsList, (event, request: unknown) => { requireSkillSender(event); return skills.list(request, event.sender); });
ipcMain.handle(IPC_CHANNELS.skillsLink, (event, identity: unknown, source: unknown) => { requireSkillSender(event); return skills.link(identity, source); });
ipcMain.handle(IPC_CHANNELS.skillsCheck, (event, identity: unknown) => { requireSkillSender(event); return skills.check(identity); });
ipcMain.handle(IPC_CHANNELS.skillsLinkAll, (event, links: unknown) => { requireSkillSender(event); return skills.linkAll(links); });
ipcMain.handle(IPC_CHANNELS.skillsCheckAll, (event, identities: unknown) => { requireSkillSender(event); return skills.checkAll(identities); });
ipcMain.handle(IPC_CHANNELS.skillsRead, (event, identity: unknown) => { requireSkillSender(event); return skills.read(identity, event.sender); });
ipcMain.handle(IPC_CHANNELS.skillsFind, (event, repository: unknown) => { requireSkillSender(event); return skills.find(repository, event.sender); });
ipcMain.handle(IPC_CHANNELS.skillsPreview, (event, identity: unknown) => { requireSkillSender(event); return skills.preview(identity); });
ipcMain.handle(IPC_CHANNELS.skillsApply, (event, identity: unknown, approval: unknown) => {
  requireSkillSender(event);
  return skills.apply(identity, approval, (message, detail) => confirmAction(event.sender, "warning", message, detail, t("main.replace")));
});
ipcMain.handle(IPC_CHANNELS.skillsRollback, (event, identity: unknown, localHash: unknown) => {
  requireSkillSender(event);
  return skills.rollback(identity, localHash, (message, detail) => confirmAction(event.sender, "warning", message, detail, t("main.rollBack")));
});
ipcMain.handle(
  IPC_CHANNELS.dotsOpenWindow,
  (event, host: unknown, dotId: unknown, draft: unknown) => isRemoteHostId(host) && isDotId(dotId) && openDotWindow(host, dotId, BrowserWindow.fromWebContents(event.sender), dotDraftOf(draft)),
);
ipcMain.handle(IPC_CHANNELS.dotsTakeDraft, (event, host: unknown, dotId: unknown) => {
  if (!isRemoteHostId(host) || !isDotId(dotId)) return null;
  const entry = dotWindows.get(`${host}:${dotId}`);
  if (!entry || entry.window !== BrowserWindow.fromWebContents(event.sender)) return null;
  const draft = entry.draft;
  entry.draft = null;
  return draft;
});
ipcMain.handle(IPC_CHANNELS.dotsHasWindow, (_event, host: unknown, dotId: unknown) => isRemoteHostId(host) && isDotId(dotId) && openDotWindowOf(host, dotId) !== null);
ipcMain.on(IPC_CHANNELS.dotsDock, (event, host: unknown, dotId: unknown, draft: unknown) => {
  if (isRemoteHostId(host) && isDotId(dotId)) {
    dockDotWindow(host, dotId, BrowserWindow.fromWebContents(event.sender), dotDraftOf(draft));
  }
});
ipcMain.on(IPC_CHANNELS.dotsReportSeen, (event, host: unknown, dotId: unknown) => {
  if (!isRemoteHostId(host) || !isDotId(dotId)) return;
  for (const window of BrowserWindow.getAllWindows()) {
    if (window.webContents !== event.sender) window.webContents.send(IPC_CHANNELS.dotsSeen, host, dotId);
  }
});
ipcMain.handle(IPC_CHANNELS.dotsSendAllowed, (_event, dotId: unknown) => isDotId(dotId) && dotSendAllowed.has(dotId));
ipcMain.on(IPC_CHANNELS.dotsAllowSend, (_event, dotId: unknown) => {
  if (isDotId(dotId)) {
    dotSendAllowed.add(dotId);
  }
});
ipcMain.handle(IPC_CHANNELS.dotsGetEnabled, () => isDotsCloudEnabled());
ipcMain.handle(IPC_CHANNELS.dotsSetEnabled, (_event, enabled: unknown) => {
  setDotsCloudEnabled(enabled === true);
  return isDotsCloudEnabled();
});
// Jira 업무 패널의 링크는 별도의 Gateway 검증 경로를 쓴다.
ipcMain.on(IPC_CHANNELS.openExternal, (_event, url: unknown) => {
  if (typeof url !== "string") return;
  if (url.startsWith("https://github.com/") || isNotionPageUrl(url) || isLinearIssueUrl(url) || isCodexLoginUrl(url)) {
    void shell.openExternal(url);
    return;
  }

});

ipcMain.handle(IPC_CHANNELS.appFocused, (event, scope: unknown) => {
  const focused = BrowserWindow.getFocusedWindow();
  return scope === "window" ? focused !== null && focused.webContents === event.sender : focused !== null;
});
ipcMain.handle(IPC_CHANNELS.zoomGet, () => windowState.zooms);
ipcMain.on(IPC_CHANNELS.zoomStep, (event, scope: unknown, direction: unknown) => {
  if (isZoomScope(scope) && isZoomDirection(direction)) stepZoom(scope, direction, event.sender);
});

ipcMain.handle(IPC_CHANNELS.settingsGet, () => appSettings);
ipcMain.handle(IPC_CHANNELS.settingsSet, (_event, settings: unknown) => {
  // renderer 는 바꾼 부분만 보낸다. 여기서 합치므로 오래된 사본을 가진 창이 다른 설정을 되돌리지 않는다.
  const previousAgentUi = appSettings.agentUi;
  appSettings = mergeSettings(appSettings, settings);
  if (appSettings.agentUi !== previousAgentUi) {
    agentUiSettingsRevision += 1;
    browserAgents.invalidateUiClaims();
  }
  saveAppSettings(appSettingsPath, appSettings);
  for (const window of BrowserWindow.getAllWindows()) {
    window.webContents.send(IPC_CHANNELS.settingsChanged, appSettings);
  }
  updateKeepAwake();
  return appSettings;
});
ipcMain.on(IPC_CHANNELS.reportAttention, (event, kernel: unknown, count: unknown) => {
  const owner = BrowserWindow.fromWebContents(event.sender);
  if (owner && mainWindows.has(owner) && event.senderFrame === event.sender.mainFrame && isAppUrl(event.sender.getURL(), event.sender)) {
    reportAttention(owner, mainWindows, kernel, count);
  }
});
ipcMain.on(IPC_CHANNELS.reportReservations, (event, count: unknown, commands: unknown) => {
  const owner = BrowserWindow.fromWebContents(event.sender);
  const counted = (value: unknown): value is number => typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
  if (!owner || !mainWindows.has(owner) || event.senderFrame !== event.sender.mainFrame ||
      !isAppUrl(event.sender.getURL(), event.sender) || !counted(count) || !counted(commands)) return;
  queuedByWindow.set(event.sender.id, { reservations: Math.min(count, 10_000), commands });
});
ipcMain.on(IPC_CHANNELS.reportUnsaved, (event, texts: unknown) => {
  const owner = BrowserWindow.fromWebContents(event.sender);
  if (!owner || !mainWindows.has(owner) || event.senderFrame !== event.sender.mainFrame || !isAppUrl(event.sender.getURL(), event.sender)) return;
  unsavedWindows.set(event.sender.id, unsavedTexts(texts));
});
ipcMain.on(IPC_CHANNELS.reportTheme, (event, choice: unknown, background: unknown) => {
  const owner = BrowserWindow.fromWebContents(event.sender);
  if (!owner || event.senderFrame !== event.sender.mainFrame || !isAppUrl(event.sender.getURL(), event.sender)) return;
  if (choice !== "system" && choice !== "light" && choice !== "dark") return;
  nativeTheme.themeSource = choice;
  // 창의 바탕은 처음에 흰색이다. 그대로 두면 어두운 화면의 창을 키울 때 새로 드러난 자리가 희다.
  if (typeof background === "string" && /^rgb\(\d{1,3}, \d{1,3}, \d{1,3}\)$/.test(background)) owner.setBackgroundColor(background);
});
ipcMain.on(IPC_CHANNELS.reportWorking, (event, working: unknown, threads: unknown, elsewhere: unknown) => {
  const owner = BrowserWindow.fromWebContents(event.sender);
  if (!owner || !mainWindows.has(owner) || event.senderFrame !== event.sender.mainFrame ||
      !isAppUrl(event.sender.getURL(), event.sender)) return;
  const active = Array.isArray(threads) ? new Set(threads.filter(id => typeof id === "string" && id.length <= 256)) : null;
  browserAgents.reportActivity(event.sender.id, active ?? workingWindows.get(event.sender.id) ?? null);
  if (working === true) {
    if (!workingWindows.has(event.sender.id)) vaultRestores.lockAll("agent_working");
    // null 이면 Codex 의 목록을 모르고 Claude 만 일한다. 그때는 마지막으로 안 상태를 쓴다.
    workingWindows.set(event.sender.id, active);
  } else {
    workingWindows.delete(event.sender.id);
  }
  if (elsewhere === true) elsewhereWindows.add(event.sender.id);
  else elsewhereWindows.delete(event.sender.id);
  updateKeepAwake();
});

/**
 * 일반 창은 현재 workspace·이슈 좌표·URL로 전용 창만 연다. 복원한 글은 전용 채널로만 간다.
 * native helper의 OS 확인 뒤에 프로필을 다시 검사한다. 일반 Gateway 메시지는 해석하지 않는다.
 */
const vaultRestores = new VaultRestoreWindows({
  source: createVaultRestoreSource({ executable: () => gatewayContext().executable }),
  inspectBackup: (archive, key, signal) => inspectBackup(gatewayContext().executable, archive, key, signal),
  exportBackup: (target, signal) => exportBackup(gatewayContext().executable, target, signal),
  profileHold: () =>
    vaultRestoreProfileHold({
      automation:
        app.commandLine.hasSwitch("remote-debugging-port") ||
        app.commandLine.hasSwitch("remote-debugging-pipe") ||
        [...process.argv, ...process.execArgv].some((argument) => /^--(inspect|remote-debugging)/.test(argument)),
      devRenderer: Boolean(process.env.ELECTRON_RENDERER_URL),
      hiddenWindows: HIDDEN_WINDOWS,
      agentWorking: workingWindows.size > 0,
    }) ?? vaultRestorePowerHold(process.platform, () => powerMonitor.getSystemIdleState(1)),
  preloadPath: join(__dirname, "../preload/vaultRestore.js"),
  // 개발 서버의 화면은 프로필 검사가 보류한다. 그래서 여기서는 빌드한 파일만 읽는다.
  loadPage: (window) => void window.loadFile(join(__dirname, "../renderer/vault-restore.html"), { query: { language: language() } }),
  hidden: HIDDEN_WINDOWS,
});
ipcMain.handle(IPC_CHANNELS.vaultRestoreOpen, (event, target: unknown) => {
  const opener = BrowserWindow.fromWebContents(event.sender);
  if (!opener || !mainWindows.has(opener) || event.senderFrame !== event.sender.mainFrame) throw new Error(t("main.restoreNoWindow"));
  if (!isVaultRestoreTarget(target)) throw new Error(t("main.restoreNoIssue"));
  vaultRestores.open(opener, target);
});
ipcMain.on(IPC_CHANNELS.vaultRestoreProjectChanged, (event) => {
  const opener = BrowserWindow.fromWebContents(event.sender);
  if (opener && mainWindows.has(opener) && event.senderFrame === event.sender.mainFrame) {
    vaultRestores.lockOpenedBy(event.sender.id, "project_switch");
  }
});

function diagnosticOwner(event: IpcMainInvokeEvent): BrowserWindow {
  const owner = BrowserWindow.fromWebContents(event.sender);
  const frame = event.senderFrame;
  if (!owner || !mainWindows.has(owner) || !frame || frame !== event.sender.mainFrame || !isAppUrl(frame.url, event.sender)) {
    throw new Error(t("main.diagNoWindow"));
  }
  return owner;
}
ipcMain.handle(IPC_CHANNELS.diagnosticsPreview, (event, versions: unknown) => {
  diagnosticOwner(event);
  return diagnosticsFor(event.sender.id).preview(versions);
});
ipcMain.handle(IPC_CHANNELS.evidencePreview, (event, target: unknown, review: unknown) =>
  openEvidencePreview(diagnosticOwner(event), gatewayContext().executable, target, review));
ipcMain.handle(IPC_CHANNELS.diagnosticsDiscard, (event, id: unknown) => {
  diagnosticOwner(event);
  diagnosticsFor(event.sender.id).discard(id);
});
ipcMain.handle(IPC_CHANNELS.diagnosticsSave, (event, id: unknown) => {
  const owner = diagnosticOwner(event);
  return diagnosticsFor(event.sender.id).save(id, async () => {
    const answer = await dialog.showSaveDialog(owner, {
      title: t("main.diagSaveTitle"), defaultPath: "akra-connection-diagnostic.json",
      filters: [{ name: "JSON", extensions: ["json"] }],
      properties: ["showOverwriteConfirmation"],
    });
    return answer.canceled ? null : answer.filePath ?? null;
  });
});

ipcMain.handle(IPC_CHANNELS.chooseFolder, async (event) => {
  const owner = BrowserWindow.fromWebContents(event.sender);
  const options = { title: t("main.chooseFolder"), properties: ["openDirectory" as const] };
  const result = owner ? await dialog.showOpenDialog(owner, options) : await dialog.showOpenDialog(options);
  return result.canceled ? null : (result.filePaths[0] ?? null);
});

ipcMain.handle(IPC_CHANNELS.freeSpace, (_event, path: unknown) => readFreeSpace([
  homedir(), app.getPath("userData"), process.env.AKRA_HOME, process.env.CODEX_HOME, path,
]));

// 검색 모델은 앱에 하나이다 (#4664). 창을 닫아도 이어서 받는다. 시험은 포장하지 않은 앱에서만 작은 파일로 바꾼다.
let openedSearchModel: SearchModel | undefined;
function searchModel(): SearchModel {
  if (openedSearchModel) return openedSearchModel;
  const release = app.isPackaged ? undefined : process.env.AKRA_DESKTOP_SEARCH_MODEL?.trim();
  openedSearchModel = new SearchModel(join(resolveAkraHome(process.platform, process.env), "search-model"), (state) => {
    for (const window of BrowserWindow.getAllWindows()) window.webContents.send(IPC_CHANNELS.searchModelChanged, state);
  }, release ? JSON.parse(readFileSync(release, "utf8")) : undefined);
  void openedSearchModel.clean();
  return openedSearchModel;
}
ipcMain.handle(IPC_CHANNELS.searchModelGet, () => searchModel().get());
ipcMain.on(IPC_CHANNELS.searchModelDownload, () => void searchModel().download());
ipcMain.on(IPC_CHANNELS.searchModelStop, () => searchModel().stop());
ipcMain.handle(IPC_CHANNELS.searchModelDiscard, () => searchModel().discard());
ipcMain.handle(IPC_CHANNELS.searchModelRemove, () => searchModel().remove());

ipcMain.handle(IPC_CHANNELS.folderExists, async (_event, path: unknown) =>
  typeof path === "string" && isAbsolute(path) && (await stat(path).catch(() => null))?.isDirectory() === true);

// 스레드의 작업 폴더를 파일 관리자로 연다 (#2841). 절대 경로이고 있는 폴더일 때만 연다. 파일은 열지 않는다 (실행 방지).
ipcMain.handle(IPC_CHANNELS.openFolder, async (_event, path: unknown) => {
  if (typeof path !== "string" || !isAbsolute(path)) return false;
  const stat = await lstat(path).catch(() => null);
  if (!stat?.isDirectory()) return false;
  return (await shell.openPath(path)) === "";
});

// Codex 앱의 공식 링크이다. 처리기가 없으면 OS 가 앱 선택 창을 띄우므로 먼저 본다 (`openInEditor` 와 같다).
const codexAppInstalled = () => app.getApplicationNameForProtocol("codex://") !== "";
ipcMain.handle(IPC_CHANNELS.codexAppKnows, (_event, codexHome: unknown) => typeof codexHome === "string" && codexAppInstalled()
  && relative(process.env.CODEX_HOME || join(homedir(), ".codex"), codexHome) === "");
ipcMain.handle(IPC_CHANNELS.openCodexThread, async (_event, threadId: unknown) => {
  if (typeof threadId !== "string" || !/^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(threadId) || !codexAppInstalled()) return false;
  return shell.openExternal(`codex://threads/${threadId}`).then(() => true, () => false);
});

/**
 * 앱 메뉴이다. "새 창" 은 창을 하나 더 열고, 그 창은 자기 Gateway 접속을 가진다 (04 §4). 같은 스레드를 여러 창에서
 * 열면 승인 요청은 모든 창에 오고, 한 창이 답하면 나머지 창에서는 `serverRequest/resolved` 로 사라진다.
 */
function installApplicationMenu(): void {
  // 설정 화면은 renderer 가 그린다. 포커스가 있는 본 창에 열라고 알린다 (plan 26 S1).
  const openSettingsItem: MenuItemConstructorOptions = {
    id: "open-settings",
    label: t("main.menuSettings"),
    accelerator: command("settings").accelerator,
    click: (_item, window) => {
      const target = window instanceof BrowserWindow && mainWindows.has(window) ? window : [...mainWindows][0];
      if (!target) return;
      if (target.isMinimized()) target.restore();
      target.webContents.send(IPC_CHANNELS.settingsOpen);
      target.focus();
    },
  };
  const menu = Menu.buildFromTemplate([
    ...(process.platform === "darwin"
      ? [
          {
            label: app.name,
            submenu: [
              { role: "about" as const },
              { type: "separator" as const },
              openSettingsItem,
              { type: "separator" as const },
              { role: "services" as const },
              { type: "separator" as const },
              { role: "hide" as const },
              { role: "hideOthers" as const },
              { role: "unhide" as const },
              { type: "separator" as const },
              { role: "quit" as const },
            ],
          },
        ]
      : []),
    {
      label: t("main.menuFile"),
      submenu: [
        ...(process.platform === "darwin" ? [] : [openSettingsItem, { type: "separator" as const }]),
        { id: "new-window", label: command("new-window").title, accelerator: command("new-window").accelerator, click: () => createWindow() },
        ...(process.platform === "win32" || process.platform === "darwin" ? [
          {
            id: "desktop-agent-pair",
            label: t("main.menuConnectCli"),
            click: (_item: Electron.MenuItem, window?: BaseWindow) => {
              if (!(window instanceof BrowserWindow) || !mainWindows.has(window)) return;
              try { desktopAgentPairing.start(window, gatewayContext()); }
              catch { void dialog.showMessageBox(window, { message: t("main.cliFailed") }); }
            },
          },
          {
            id: "desktop-agent-disconnect",
            label: t("main.menuDisconnectCli"),
            click: (_item: Electron.MenuItem, window?: BaseWindow) => {
              if (window instanceof BrowserWindow && mainWindows.has(window)) desktopAgentPairing.stop(window.webContents.id);
            },
          },
        ] : []),
        { type: "separator" },
        { role: "close", label: t("main.closeWindow") },
      ],
    },
    { role: "editMenu" },
    {
      label: t("main.menuView"),
      submenu: [
        { id: "zoom-in", label: t("main.zoomIn"), accelerator: command("zoom-in").accelerator, click: (_item, window) => zoomFromMenu(window, "in") },
        // 미국 자판에서 Shift 없이 누르는 글쇠는 `=` 이다. 같은 동작을 숨긴 항목으로 한 번 더 건다.
        { label: t("main.zoomIn"), accelerator: "CmdOrCtrl+=", visible: false, acceleratorWorksWhenHidden: true, click: (_item, window) => zoomFromMenu(window, "in") },
        { id: "zoom-out", label: t("main.zoomOut"), accelerator: command("zoom-out").accelerator, click: (_item, window) => zoomFromMenu(window, "out") },
        { id: "zoom-reset", label: t("main.zoomReset"), accelerator: command("zoom-reset").accelerator, click: (_item, window) => zoomFromMenu(window, "reset") },
        { type: "separator" },
        { id: "reload", label: t("common.refresh"), accelerator: "CmdOrCtrl+R", click: (_item, window) => reloadFromMenu(window) },
        { role: "toggleDevTools" },
        { type: "separator" },
        { role: "togglefullscreen" },
      ],
    },
    { role: "windowMenu" },
  ]);
  Menu.setApplicationMenu(menu);
}

void app.whenReady().then(async () => {
  // Resolve once without blocking main. Windows must not connect before the native profile is known.
  if (!BLUEPRINT) {
    try {
      gatewayLaunch = await resolveGatewayLaunchContext(repositoryRoot(), {
        signal: gatewayLaunchAbort.signal,
        ...(app.isPackaged && { resourcesDir: process.resourcesPath }),
      });
    } catch (error) {
      // Keep the failure for every connection path; an old or incompatible Gateway needs an update/restart.
      gatewayLaunchError = error;
    }
  }
  if (closingAgents) return;
  installApplicationMenu();
  exitGuard.prepareTray();
  powerMonitor.on("lock-screen", () => desktopAgentPairing.setHold("locked", true));
  powerMonitor.on("unlock-screen", () => desktopAgentPairing.setHold("locked", false));
  powerMonitor.on("suspend", () => desktopAgentPairing.setHold("suspended", true));
  powerMonitor.on("resume", () => desktopAgentPairing.setHold("suspended", false));
  // OS 화면 잠금과 절전은 열려 있는 로컬 복원본을 다시 잠근다 (#2427).
  powerMonitor.on("lock-screen", () => vaultRestores.lockAll("os_lock"));
  powerMonitor.on("unlock-screen", () => vaultRestores.releasePowerHold("os_lock"));
  powerMonitor.on("suspend", () => vaultRestores.lockAll("suspend"));
  powerMonitor.on("resume", () => vaultRestores.releasePowerHold("suspend"));
  if (managedTunnel && !BLUEPRINT) {
    void managedTunnel.installed().then(installed => {
      if (installed?.desktopManagedOwnershipVersion === 1 && !closingAgents) return ensureRuntime();
    }).catch(() => {});
  }
  createWindow();
  void delegatedChatController.refresh();
  app.on("activate", () => {
    exitGuard.restore();
    if (BrowserWindow.getAllWindows().length === 0) {
      createWindow();
    }
  });
  // 사용자가 앱을 한 번 더 켰다. 새 앱은 바로 끝나고(`bootstrap.ts`) 이 앱이 창을 보인다.
  app.on("second-instance", () => {
    if (closingAgents) {
      if (!HIDDEN_WINDOWS) app.relaunch();
      return;
    }
    exitGuard.restore();
    if (HIDDEN_WINDOWS) return;
    const [window] = [...mainWindows].sort((a, b) => (focusOrder.get(b.webContents.id) ?? 0) - (focusOrder.get(a.webContents.id) ?? 0));
    if (!window) {
      createWindow();
      return;
    }
    if (window.isMinimized()) window.restore();
    window.focus();
  });
});

// 셸은 앱과 함께 끝난다. Gateway 데몬과 다르다.
let closingAgents = false;
let readyToQuit = false;
app.on("before-quit", event => {
  if (readyToQuit) return;
  event.preventDefault();
  if (closingAgents || !exitGuard.allow(BrowserWindow.getAllWindows(), true)) return;
  closingAgents = true;
  exitGuard.dispose();
  gatewayLaunchAbort.abort();
  openedSearchModel?.stop();
  for (const service of issueConfirmations.values()) service.invalidate();
  issueConfirmations.clear();
  terminals.closeAll();
  clearTimeout(manualCheck);
  void browserAgents.close().catch((error: unknown) =>
    console.error("Browser bridge shutdown failed", error instanceof Error ? error.message : "unknown error")
  ).then(() => {
    readyToQuit = true;
    app.quit();
  });
});

app.on("window-all-closed", () => {
  // Gateway 데몬은 앱과 별개로 계속 실행된다 (D-06).
  if (process.platform !== "darwin") {
    app.quit();
  }
});
