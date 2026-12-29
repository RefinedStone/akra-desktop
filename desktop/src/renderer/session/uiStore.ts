// 화면 틀의 상태이다: 어떤 보기와 패널이 열려 있는지. 대화 상태는 `desktopStore` 에 있다.
import { t } from "../../shared/i18n";
import { askConfirm } from "../design/askConfirm";
import { isPanelId, type PanelId } from "../extensions/panelDefinitions";
export type { PanelId } from "../extensions/panelDefinitions";
import { useMemo } from "react";
import { create, type StoreApi } from "zustand";

import { INITIAL_NAV, type NavEntry, type NavHistory, pushNav } from "./navHistory";
import { noteUnsavedText, unsavedQuestion } from "./unsavedEdits";
import { forgetStoredDrafts, saveDraft, storedDraftRecords } from "./draftStorage";
import { checkBundle, type FileAttachment } from "../conversation/fileAttachment";
export { storedDrafts } from "./draftStorage";
import type { ZoomFactors } from "../../shared/zoom";
import { CLAUDE_HOST, DOTS_CLOUD_HOST, isRemoteHostId } from "../../shared/bridge";
export { DOTS_CLOUD_HOST } from "../../shared/bridge";

export type View = "home" | "thread" | "fleet" | "remote";
export type Theme = "light" | "dark";
/** 설정의 묶음이다 (plan 52). */
export type SettingsGroupId = "screen" | "chat" | "connect" | "notify" | "extensions";
export type Overlay = "palette" | "shortcuts" | "settings" | "diagnostics" | "new-features";

/** 단축키 표시에 쓰는 보조 키 이름이다. macOS 는 ⌘, 나머지는 Ctrl 이다. */
export const MOD_KEY = navigator.userAgent.includes("Mac") ? "⌘" : "Ctrl+";
/** 터미널 출력에서 찾는 키이다. Ctrl+F 는 셸의 것이다. */
export const TERMINAL_FIND_KEYS = navigator.userAgent.includes("Mac") ? "⌘F" : "Ctrl+⇧F";
export const ON_WINDOWS = navigator.userAgent.includes("Windows");
/** 입력창에서 추론 수준을 한 단계 낮추고 높이는 키이다. Codex CLI 와 같다. */
export const EFFORT_KEYS = navigator.userAgent.includes("Mac") ? "⌥, · ⌥." : "Alt+, · Alt+.";

export interface Toast {
  id: number;
  text: string;
  /** 있으면 단추를 보인다. */
  action?: { readonly label: string; run(): void } | undefined;
}

export interface ReviewFolder { readonly threadId: string; readonly folder: string }

/** 격리 공간의 기준으로 고른 브랜치이다. `key` 는 종류와 이름이다. */
export interface HomeBase { readonly cwd: string; readonly key: string; readonly name: string }

export interface UiState {
  theme: Theme;
  /** 사람이 고른 것이다. `system` 이면 `theme` 이 운영체제를 따른다. */
  themeChoice: ThemeChoice;
  themeRevision: number;
  view: View;
  sidebarOpen: boolean;
  /** 좁은 창에서 오른쪽 칸을 연 채로 사용자가 사이드바를 다시 열었다. 칸을 닫으면 지운다. */
  sidebarKept: boolean;
  panel: PanelId | null;
  /** 문서 패널에 연, 답이 가리키는 문서이다. 보기와 대화마다 있다. `shownDocument` 로 읽는다. */
  documents: Readonly<Record<string, ShownDocument | null>>;
  reviewMode: "normal" | "local";
  /** 변경 패널이 보이는, 대화가 바꾼 다른 저장소이다. 그 대화에서만 쓴다. 없으면 대화의 작업 폴더이다. */
  reviewFolder: ReviewFolder | null;
  /** 현재 패널이 작업 본문 영역을 채운다. 패널을 바꾸거나 닫으면 복원한다. */
  panelMaximized: boolean;
  reviewLayout: "auto" | "split" | "conversation";
  terminalOpen: boolean;
  /** 터미널을 보일 폴더의 요청이다. 터미널 영역이 한 번 따른다. */
  terminalRequest: { readonly folder: string | null; readonly command?: string; readonly threadId?: string } | null;
  /** 화면을 덮는 창은 한 번에 하나만 열린다. */
  overlay: Overlay | null;
  /** 설정을 열 때 처음 볼 묶음이다. null 이면 맨 위이다. */
  settingsGroup: SettingsGroupId | null;
  /** 대화 안 찾기 막대가 열려 있다 (plan 26 R1). */
  findOpen: boolean;
  /** 명령 창에서 찾은 글이다. 그 대화를 읽으면 찾기 막대가 받아 그 자리로 간다. */
  findRequest: string | null;
  /** 이 창의 이동 기록이다 (plan 26 N1). */
  nav: NavHistory;
  /** A → 홈 → A도 구별하는 사용자의 화면 이동 세대이다. */
  navigationRevision: number;
  /** 확대 값을 바꾼 직후에 잠깐 보이는 영역과 배율이다 (예: "본문 175%"). null 이면 보이지 않는다. */
  zoomNotice: string | null;
  /** main 이 가진 영역별 확대 값이다 (#2626). 값이 없는 영역은 100% 이다. */
  zooms: ZoomFactors;
  /** 새 스레드 화면이 고른 작업 폴더이다. null 이면 보낼 때 폴더를 고르게 한다. */
  homeCwd: string | null;
  homeWorkspaceMode: "existing" | "isolated";
  /** 그 폴더의 격리 공간이 시작할 브랜치이다. null 이면 폴더의 지금 커밋에서 시작한다. */
  homeBase: HomeBase | null;
  /** 입력창에 쓰던 글이다. 키는 스레드 id 이고, 새 스레드 화면은 `HOME_DRAFT` 이다. 보기를 바꿔도 남는다. */
  drafts: Record<string, string>;
  fileLists: Record<string, readonly FileAttachment[]>;
  draftRevisions: Record<string, number>;
  draftTextRevisions: Record<string, number>;
  memoryOnly: Record<string, boolean>;
  toasts: Toast[];
  /** 원격 호스트(클라우드 에이전트, plan 25)의 구역을 켰다. 기본값은 꺼짐이고, 꺼져 있으면 접속하지 않는다. */
  remoteAgents: boolean;
  /**
   * 제한된 쓰기를 허용한 원격 호스트이다 (plan 37 A2, ChatGPT PoC). 기본값은 빈 목록이다. `remoteAgents`(Dots)와
   * 따로 켠다. 여기 있는 호스트는 Dots 를 꺼도 사이드바에 보인다. Dots 클라우드 호스트는 넣지 않는다.
   */
  remoteWriteHosts: string[];
  /** 이 PC 의 Claude Code 대화를 볼 수 있다는 줄을 닫았거나, 그 대화를 켠 적이 있다. */
  claudeOfferDone: boolean;
  /** `remote` 보기가 보여 주는 호스트이다. */
  remoteHost: string | null;
  /**
   * 옆 칸에 열어 둔 dot 과의 대화이다 (D-19). 보기(`view`)와 따로 있다: 스레드로 일하는 동안 옆에 남는다.
   * null 이면 옆 칸이 없다.
   */
  dotDock: { host: string; dotId: string; workRoom?: string } | null;
  /**
   * 옆 칸에 열어 둔 ChatGPT 대화이다 (plan 25). dot 옆 칸과 같은 자리를 쓰므로 하나만 열린다. null 이면 없다.
   */
  chatDock: { host: string; chatId: string } | null;
  /**
   * dot 마다 마지막 전송의 상태이다. 화면 밖에 둔다: 답을 기다리는 사이 다른 화면을 보고 와도 "전송 중"과 그 결과가 남는다.
   * 쓰던 글도 화면 밖에 남으므로, 이것이 없으면 같은 글을 한 번 더 보낼 수 있다.
   */
  dotSends: Readonly<Record<string, DotSend>>;
}

const REMOTE_AGENTS_KEY = "akra.remoteAgents";
const CLAUDE_OFFER_KEY = "akra.claudeOffer";
const REVIEW_BESIDE_KEY = "akra.desktop.reviewBeside";

function storedFlag(key: string): boolean {
  try {
    return window.localStorage.getItem(key) === "1";
  } catch {
    return false;
  }
}

const REMOTE_WRITE_HOSTS_KEY = "akra.remoteWriteHosts";

function storedRemoteWriteHosts(): string[] {
  try {
    const value: unknown = JSON.parse(window.localStorage.getItem(REMOTE_WRITE_HOSTS_KEY) ?? "[]");
    return Array.isArray(value) ? value.filter((host): host is string => isRemoteHostId(host) && host !== DOTS_CLOUD_HOST) : [];
  } catch {
    return [];
  }
}

/** 원격 호스트의 제한된 쓰기를 켜고 끈다 (plan 37 A2). Dots 클라우드 호스트는 바꾸지 않는다. */
export function setRemoteHostWrites(host: string, allow: boolean): void {
  if (!isRemoteHostId(host) || host === DOTS_CLOUD_HOST) return;
  const others = useUiStore.getState().remoteWriteHosts.filter((entry) => entry !== host);
  const next = allow ? [...others, host] : others;
  try {
    window.localStorage.setItem(REMOTE_WRITE_HOSTS_KEY, JSON.stringify(next));
  } catch {
    // 저장하지 못하면 이 창에서만 유지된다.
  }
  set({ remoteWriteHosts: next });
  if (host === CLAUDE_HOST) finishClaudeOffer();
}

/** 설정에서 켜고 끈 사람에게도 다시 권하지 않는다. */
export function finishClaudeOffer(): void {
  try {
    window.localStorage.setItem(CLAUDE_OFFER_KEY, "1");
  } catch {
    // 저장하지 못하면 이 창에서만 유지된다.
  }
  set({ claudeOfferDone: true });
}

/**
 * 세션과 사이드바가 다루는 원격 호스트이다. Dots 를 켰으면 Gateway 의 모든 원격 호스트, 아니면 쓰기를 허용한 것만이다.
 * 이 PC 의 Claude Code 대화는 Dots 와 관계가 없으므로 따로 켰을 때만 넣는다.
 */
export function shownRemoteHosts(remoteAgents: boolean, writeHosts: readonly string[], remoteHostKey: string): string[] {
  const hosts = remoteHostKey ? [...new Set(remoteHostKey.split(","))] : [];
  return hosts.filter((host) => (remoteAgents && host !== CLAUDE_HOST) || writeHosts.includes(host));
}

/** 계정 목록은 실행 호스트 수와 무관하게 cloud에서만 소비한다. */
export function accountServiceHost(remoteAgents: boolean, remoteHostKey: string): typeof DOTS_CLOUD_HOST | null {
  return remoteAgents && remoteHostKey.split(",").includes(DOTS_CLOUD_HOST) ? DOTS_CLOUD_HOST : null;
}

const THEME_KEY = "akra.theme";

export type ThemeChoice = Theme | "system";

/** 사용자가 고른 밝기이다. 고른 적이 없으면 운영체제를 따른다. */
function themeChoice(): ThemeChoice {
  try {
    const stored = window.localStorage.getItem(THEME_KEY);
    if (stored === "dark" || stored === "light") return stored;
  } catch {
    // 저장소를 읽지 못하면 운영체제의 설정을 따른다.
  }
  return "system";
}

const themeOf = (choice: ThemeChoice): Theme => choice !== "system" ? choice : window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";

/** 다른 창이 바꾼 밝기와 켠 호스트를 따라간다. 운영체제가 어두워질 때에도 따라간다. 본 창과 dot 창이 함께 쓴다. */
export function followOtherWindows(): () => void {
  const dark = window.matchMedia("(prefers-color-scheme: dark)");
  // 저장하지 못한 선택은 이 창에만 있다. 운영체제가 바뀔 때 저장소를 다시 읽으면 그 선택을 잃는다.
  const onSystem = () => showTheme(useUiStore.getState().themeChoice);
  const onStorage = ({ key }: StorageEvent) => {
    if (key === THEME_KEY) showTheme(themeChoice());
    // 옛 목록을 들고 있으면, 이 창에서 다른 호스트를 켤 때 그 창이 켠 것을 지운다.
    if (key === REMOTE_WRITE_HOSTS_KEY) set({ remoteWriteHosts: storedRemoteWriteHosts() });
    if (key === CLAUDE_OFFER_KEY) set({ claudeOfferDone: storedFlag(CLAUDE_OFFER_KEY) });
    if (key === REMOTE_AGENTS_KEY) set({ remoteAgents: storedFlag(REMOTE_AGENTS_KEY) });
  };
  window.addEventListener("storage", onStorage);
  dark.addEventListener("change", onSystem);
  return () => { window.removeEventListener("storage", onStorage); dark.removeEventListener("change", onSystem); };
}

let discardAllowed = false;

/** 사용자가 이미 버리겠다고 답했다. `run` 이 바로 하는 패널 변경은 다시 묻지 않는다. */
export function discardingUnsaved(run: () => void): void {
  discardAllowed = true;
  try { run(); } finally { discardAllowed = false; }
}

/** 버릴지 묻는 동안 기다리는 일이다. 그사이에 다른 패널을 부르면 마지막 것으로 바뀐다. */
let leaving: (() => void) | null = null;

function askToLeave(question: string, go: () => void): void {
  const asking = leaving !== null;
  leaving = go;
  if (asking) return;
  void askConfirm(question, t("common.close")).then((discard) => {
    const next = leaving!;
    leaving = null;
    if (discard) discardingUnsaved(next);
    // 남은 패널과 그사이에 열린 옆 칸이 좁은 창에 함께 있지 않게 한다.
    else fitSideColumns();
  });
}

/**
 * 패널에서 볼 자리를 정하고 여는 일은 이것으로 한다. 버릴 글이 있으면 답을 들은 뒤에 `run` 을 한다. 그래서 취소한 자리가 남지 않고,
 * 오래 생각해도 자리를 잃지 않는다.
 */
export function openingPanel(panel: PanelId, run: () => void): void {
  const question = unsavedQuestion();
  if (question === null || discardAllowed || useUiStore.getState().panel === panel) run();
  else askToLeave(question, run);
}

/**
 * 버릴 글이 있는 패널을 바꾸거나 닫기 전에 묻는다. 패널을 바꾸는 곳이 많아서 저장소에서 한 번만 막는다. 함께 바뀌는 보기와 나머지는
 * 바로 바꾸고 패널만 답을 기다린다.
 */
function askBeforeLeavingPanel(store: StoreApi<UiState>): void {
  const apply = store.setState;
  const guarded = (partial: Parameters<typeof apply>[0]): void => {
    const state = store.getState();
    const change = typeof partial === "function" ? partial(state) : partial;
    const question = unsavedQuestion();
    if (question === null || discardAllowed || change.panel === undefined || change.panel === state.panel) { apply(change); return; }
    apply({ ...change, panel: state.panel, panelMaximized: state.panelMaximized });
    const { panel } = change;
    askToLeave(question, () => apply({ panel, panelMaximized: false }));
  };
  store.setState = guarded as typeof apply;
}

const restoredRecords = storedDraftRecords();
export const useUiStore = create<UiState>((_set, _get, store) => { askBeforeLeavingPanel(store); return ({
  theme: themeOf(themeChoice()),
  themeChoice: themeChoice(),
  themeRevision: 0,
  view: "home",
  sidebarOpen: true,
  sidebarKept: false,
  panel: null,
  documents: {},
  reviewFolder: null,
  reviewMode: "normal",
  reviewLayout: "auto",
  panelMaximized: false,
  terminalOpen: false,
  terminalRequest: null,
  overlay: null,
  settingsGroup: null,
  findOpen: false,
  findRequest: null,
  nav: INITIAL_NAV,
  navigationRevision: 0,
  zoomNotice: null,
  zooms: {},
  homeCwd: null,
  homeWorkspaceMode: "existing",
  homeBase: null,
  drafts: Object.fromEntries(restoredRecords.map((r) => [r.key, r.text])),
  fileLists: Object.fromEntries(restoredRecords.map((r) => [r.key, r.attachments ?? []])),
  draftRevisions: Object.fromEntries(restoredRecords.map((r) => [r.key, r.revision])),
  draftTextRevisions: {},
  memoryOnly: {},
  toasts: [],
  remoteAgents: storedFlag(REMOTE_AGENTS_KEY),
  claudeOfferDone: storedFlag(CLAUDE_OFFER_KEY),
  remoteWriteHosts: storedRemoteWriteHosts(),
  remoteHost: null,
  dotDock: null,
  chatDock: null,
  dotSends: {},
}); });

const set = useUiStore.setState;

/** 알아차리는 시간과 한 글자를 읽는 시간이다. 긴 실패 이유도 끝까지 읽을 수 있다. */
const TOAST_NOTICE_MS = 1500, TOAST_CHARACTER_MS = 90, TOAST_MIN_MS = 2800, TOAST_MAX_MS = 30_000;
/** 단추가 있는 알림을 보이는 시간이다. 잘못 지운 것을 알아차리고 "되돌리기"를 누를 만큼 길다. */
const TOAST_ACTION_MS = 10_000;
const TOAST_TICK_MS = 200;
/** 자리를 비운 동안 쌓인 알림이 화면을 덮지 않게 한다. */
const TOASTS_SHOWN = 5;
let toastCounter = 0;

export function dismissToast(id: number): void {
  set((state) => ({ toasts: state.toasts.filter((item) => item.id !== id) }));
}

function addToast(text: string, action?: Toast["action"]): number {
  toastCounter += 1;
  const id = toastCounter;
  set((state) => ({ toasts: [...state.toasts, { id, text, action }].slice(-TOASTS_SHOWN) }));
  return id;
}

/** 일이 끝날 때까지 남는 알림이다. 돌려준 함수가 닫는다. */
export function progressToast(text: string): () => void {
  const id = addToast(text);
  return () => dismissToast(id);
}

export function toast(text: string, run?: () => void, label = t("common.undo")): void {
  const id = addToast(text, run && { label, run });
  let left = Math.min(TOAST_MAX_MS, Math.max(run ? TOAST_ACTION_MS : TOAST_MIN_MS, TOAST_NOTICE_MS + text.length * TOAST_CHARACTER_MS));
  // 이 창을 보고 있을 때만 센다. push 는 몇 분이 걸려서, 다른 창에서 일하다가 실패를 놓칠 수 있다.
  const timer = window.setInterval(() => {
    if (document.hasFocus()) left -= TOAST_TICK_MS;
    // 닫았거나 다섯 개에서 밀려난 알림은 더 세지 않는다.
    if (left > 0 && useUiStore.getState().toasts.some((item) => item.id === id)) return;
    window.clearInterval(timer);
    dismissToast(id);
  }, TOAST_TICK_MS);
}

function reviewAfterNavigation(state: UiState): Partial<UiState> {
  // 대화를 옮길 때 중단한 검토가 새 대화를 가리지 않도록 한다.
  if (state.panel !== "review") return { reviewLayout: "auto" };
  return state.reviewLayout === "conversation"
    ? { panel: null, reviewLayout: "auto" }
    : { reviewLayout: "split" };
}

function viewOf(entry: NavEntry): Partial<UiState> {
  return entry.view === "remote" ? { view: "remote", remoteHost: entry.host } : { view: entry.view };
}

export interface ShownDocument {
  readonly folder: string;
  readonly path: string;
  /** 링크가 가리킨 제목이다. 처음 그릴 때 한 번 간다. */
  readonly heading: string | undefined;
  /** 이 문서의 링크를 누른 앞 문서이다. */
  readonly from: ShownDocument | null;
}

const placeKey = ({ nav }: UiState) => JSON.stringify(nav.entries[nav.index]);

/** 지금 보는 대화에서 연 문서이다. */
export const shownDocument = (state: UiState): ShownDocument | null => state.documents[placeKey(state)] ?? null;

export function showDocument(document: ShownDocument | null): void {
  set((state) => ({ documents: { ...state.documents, [placeKey(state)]: document } }));
}

/** 화면에 있는 대화의 호스트이다. 대화가 없는 화면이면 null 이다. */
export function conversationHost({ view, remoteHost }: Pick<UiState, "view" | "remoteHost">): string | null {
  return view === "remote" ? remoteHost : view === "thread" ? "local" : null;
}

/** 보기를 바꾸고 이동 기록에 적는다. 보기를 바꾸는 곳은 모두 이것을 쓴다. 스레드의 내용은 부르는 쪽이 연다. */
export function visit(entry: NavEntry): void {
  set((state) => ({ ...viewOf(entry), ...reviewAfterNavigation(state), panelMaximized: false, overlay: null, findOpen: false, findRequest: null, nav: pushNav(state.nav, entry), navigationRevision: state.navigationRevision + 1 }));
}

/** 뒤로 가기와 앞으로 가기가 쓴다. 기록의 자리만 옮기고 새로 적지 않는다. */
export function showNavEntry(nav: NavHistory): NavEntry | null {
  const entry = nav.entries[nav.index] ?? null;
  if (entry) set(state => ({ ...viewOf(entry), ...reviewAfterNavigation(state), panelMaximized: false, overlay: null, findOpen: false, findRequest: null, nav, navigationRevision: state.navigationRevision + 1 }));
  return entry;
}

export function showView(view: "home" | "fleet"): void {
  visit({ view });
}

/** 새 스레드 화면을 연다. `cwd` 를 주면 그 폴더를 고른 상태로 연다. */
export function showHome(cwd?: string): void {
  visit({ view: "home" });
  if (cwd) set({ homeCwd: cwd });
}

const ZOOM_NOTICE_MS = 1200;
let zoomNoticeTimer: number | undefined;

/** 바뀐 영역과 배율을 잠깐 보인다 (plan 26 Z2). */
export function showZoomNotice(text: string): void {
  window.clearTimeout(zoomNoticeTimer);
  set({ zoomNotice: text });
  zoomNoticeTimer = window.setTimeout(() => set({ zoomNotice: null }), ZOOM_NOTICE_MS);
}

/** 새 스레드 화면 입력창의 초안 키이다. */
export const HOME_DRAFT = "home";

export type DotSend = Readonly<{ phase: "sending" } | { phase: "sent"; at: number } | { phase: "failed"; message: string }>;

/** dot 에 보내기 시작했거나 그 답이나 오류가 온 것을 적는다. */
export function setDotSend(dotId: string, send: DotSend): void {
  set((state) => ({ dotSends: { ...state.dotSends, [dotId]: send } }));
}

/** dot 에게 쓰던 글의 초안 키이다. */
export function dotDraftKey(dotId: string): string {
  return `dot:${dotId}`;
}

export function setDraft(key: string, text: string): void {
  saveContents(key, text, useUiStore.getState().fileLists[key] ?? []);
}

/** 칸이 여럿인 양식의 초안이다. 글 초안과 같은 저장소에 JSON 으로 둔다. 패널을 닫거나 다른 대화로 옮겨도 남는다. */
export function useFormDraft<T extends object>(key: string): T | null {
  const text = useUiStore((state) => state.drafts[key]);
  return useMemo(() => parseForm<T>(text), [text]);
}

/** 지금 저장된 양식이다. 늦게 온 답이 그사이에 고친 양식을 덮지 않게 할 때 쓴다. */
export function formDraft<T extends object>(key: string): T | null {
  return parseForm<T>(useUiStore.getState().drafts[key]);
}

/** `null` 이면 지운다. */
export function setFormDraft(key: string, form: object | null): void {
  setDraft(key, form ? JSON.stringify(form) : "");
}

function parseForm<T extends object>(text: string | undefined): T | null {
  try { return text ? JSON.parse(text) as T : null; } catch { return null; }
}

export function migrateThreadDraft(legacyKey: string, scopedKey: string): void {
  if (legacyKey === scopedKey) return;
  const state = useUiStore.getState();
  const legacy = state.drafts[legacyKey];
  if (state.drafts[scopedKey] !== undefined || !legacy) return;
  setDraft(scopedKey, legacy);
  if (!useUiStore.getState().memoryOnly[scopedKey]) setDraft(legacyKey, "");
}

export function setFileList(key: string, files: readonly FileAttachment[]): void {
  checkBundle(files);
  saveContents(key, useUiStore.getState().drafts[key] ?? "", files);
}

/** 다른 곳으로 넘긴 글과 의견을 지운다. 빼 둔 의견은 넘기지 않았으므로 남긴다. */
export function clearHandedDraft(key: string): void {
  clearSentDraft(key, "", (useUiStore.getState().fileLists[key] ?? []).filter((file) => file.included));
}

/** 보낸 글과 첨부를 한 번에 지운다. 나누어 지우면 첫 저장이 다른 창의 새 초안을 덮는다. `text` 는 보낸 뒤에 쓴 글이다. */
export function clearSentDraft(key: string, text: string, sent: readonly FileAttachment[]): void {
  saveContents(key, text, (useUiStore.getState().fileLists[key] ?? []).filter((file) => !sent.includes(file)), true);
}

/** 영구히 지운 대화에 보내지 않은 글과 의견을 모두 지운다. */
export function forgetDrafts(threadId: string): void {
  forgetStoredDrafts(threadId);
  const { drafts, fileLists } = useUiStore.getState();
  for (const key of Object.keys(drafts)) if (key.includes(threadId)) clearSentDraft(key, "", fileLists[key] ?? []);
}

function saveContents(key: string, text: string, files: readonly FileAttachment[], handed = false): void {
  const saved = saveDraft(key, text, files, handed);
  set((state) => ({ drafts: { ...state.drafts, [key]: text }, fileLists: { ...state.fileLists, [key]: files },
    draftRevisions: { ...state.draftRevisions, [key]: Math.max(Date.now(), (state.draftRevisions[key] ?? 0) + 1) },
    draftTextRevisions: state.drafts[key] === text ? state.draftTextRevisions
      : { ...state.draftTextRevisions, [key]: (state.draftTextRevisions[key] ?? 0) + 1 },
    memoryOnly: { ...state.memoryOnly, [key]: !saved } }));
  const { memoryOnly, drafts, fileLists } = useUiStore.getState();
  noteUnsavedText("draft", Object.keys(memoryOnly).some((each) => memoryOnly[each] && (drafts[each]?.trim() || fileLists[each]?.length)));
}

/** 글을 새 스레드 화면의 입력창에 채운다. 바로 보내지 않는다. 쓰던 글이 있으면 그 뒤에 붙인다. */
export function handOffToNewThread(text: string): void {
  visit({ view: "home" });
  const written = useUiStore.getState().drafts[HOME_DRAFT] ?? "";
  if (written.includes(text)) return;
  setDraft(HOME_DRAFT, written.trim() ? `${written}\n\n${text}` : text);
}

/** 이 폭보다 좁은 창에는 오른쪽 패널과 dot 옆 칸을 함께 둘 자리가 없다. 나중에 연 것만 남긴다. */
const TWO_SIDE_COLUMNS_MIN_WIDTH = 1400;

export function isNarrowWindow(): boolean {
  return window.innerWidth < TWO_SIDE_COLUMNS_MIN_WIDTH;
}

/** 옆 칸(dot, ChatGPT 대화)이 열려 있다. */
export const isDockOpen = (state: Pick<UiState, "dotDock" | "chatDock">): boolean => state.dotDock !== null || state.chatDock !== null;

/** 이 폭까지는 사이드바, 대화, 오른쪽 칸을 함께 두면 대화를 읽을 자리가 없다. */
export const COMPACT_MAX_WIDTH = 1152;

/** 좁은 창에서 오른쪽 칸이 자리를 쓴다. 대화로 돌아가려고 숨긴 변경 패널은 자리를 쓰지 않는다. */
export const isCrowded = (state: UiState, compact: boolean): boolean => compact && (isDockOpen(state)
  || (state.panel !== null && !(state.panel === "review" && state.reviewLayout === "conversation")));

/** 사이드바는 오른쪽 칸에 자리를 내준다. 칸을 닫거나 창을 넓히면 돌아온다. */
export const isSidebarShown = (state: UiState, compact: boolean): boolean =>
  state.sidebarOpen && (state.sidebarKept || !isCrowded(state, compact));

export function toggleSidebar(): void {
  set((state) => {
    const compact = window.innerWidth <= COMPACT_MAX_WIDTH;
    const open = !isSidebarShown(state, compact);
    return { sidebarOpen: open, sidebarKept: open && isCrowded(state, compact) };
  });
}

/**
 * 창이 좁아졌다. 오른쪽 패널과 dot 옆 칸이 둘 다 열려 있으면 옆 칸을 닫는다. 옆 칸은 다시 열기 쉽고, 쓰던 글과
 * 보내기 허락이 남는다.
 */
export function fitSideColumns(): void {
  const state = useUiStore.getState();
  if (state.panel !== null && isNarrowWindow()) {
    if (state.dotDock !== null) set({ dotDock: null });
    if (state.chatDock !== null) set({ chatDock: null });
  }
}

/** 설정을 연다. 묶음을 주면 그 묶음부터 보인다 (plan 52). */
export function openSettings(settingsGroup: SettingsGroupId | null = null): void {
  set({ overlay: "settings", settingsGroup });
}

/** 좁은 창에서 변경 패널을 여는 모양이다. 다른 창에서 고른 값도 따르도록 열 때 읽는다. */
const chosenReviewLayout = (): UiState["reviewLayout"] => (storedFlag(REVIEW_BESIDE_KEY) ? "split" : "auto");

/** 오른쪽 패널을 연다. 패널을 여는 곳은 모두 이것을 쓴다: 좁은 창에서는 옆 칸을 닫아 자리를 만든다. */
export function openPanel(panel: PanelId, reviewMode: UiState["reviewMode"] = "normal"): void {
  if (!isPanelId(panel)) { set({ panel: null, panelMaximized: false }); return; }
  set((state) => ({ panel, reviewMode, reviewLayout: chosenReviewLayout(), panelMaximized: false, overlay: null, dotDock: isNarrowWindow() ? null : state.dotDock, chatDock: isNarrowWindow() ? null : state.chatDock }));
}

/** 변경 패널에 볼 폴더를 고르고 연다. */
export function openReview(reviewFolder: ReviewFolder | null = null): void {
  openingPanel("review", () => { set({ reviewFolder }); openPanel("review"); });
}

/** 좁은 창에서 변경 패널을 대화 옆에 둘지, 넓게 볼지 고른다. 다음에 열 때도 그렇게 연다. */
export function chooseReviewBeside(beside: boolean): void {
  try {
    window.localStorage.setItem(REVIEW_BESIDE_KEY, beside ? "1" : "0");
  } catch {
    // 저장하지 못하면 지금 연 패널에만 쓴다.
  }
  set({ reviewLayout: beside ? "split" : "auto" });
}

/** 넓힌 상태도 되돌린다. 남으면 본문이 숨은 빈 화면이 된다. */
export const closePanel = (): void => set({ panel: null, panelMaximized: false });

export function togglePanel(panel: PanelId): void {
  const state = useUiStore.getState();
  if (panel === "review" && state.panel === panel && state.reviewLayout === "conversation") {
    set({ reviewLayout: chosenReviewLayout() });
  } else if (state.panel === panel) {
    set({ panel: null, panelMaximized: false, overlay: null });
  } else {
    openPanel(panel);
  }
}

/** 그 폴더(null 이면 홈)의 터미널을 보인다. 전에 연 터미널은 다른 폴더에 있을 수 있다. `command` 가 있으면 새 터미널에서 실행한다. */
export function openTerminal(folder: string | null, command?: string, threadId?: string): void {
  set({ terminalOpen: true, terminalRequest: { folder, ...(command && { command }), ...(threadId && { threadId }) }, overlay: null });
}

export function toggleTerminal(): void {
  set((state) => ({ terminalOpen: !state.terminalOpen, overlay: null }));
}

function setRemoteAgents(enable: boolean): void {
  try {
    window.localStorage.setItem(REMOTE_AGENTS_KEY, enable ? "1" : "0");
  } catch {
    // 저장하지 못하면 이 창에서만 유지된다.
  }
  set({ remoteAgents: enable, overlay: null });
}

/**
 * dot 과의 대화를 옆 칸에 연다 (D-19). 보던 화면은 그대로 둔다. 좁은 창에서는 오른쪽 패널을 닫아 자리를 만든다.
 */
export function showDot(host: string, dotId: string, workRoom?: string): void {
  set((state) => ({ dotDock: { host, dotId, workRoom }, chatDock: null, overlay: null, panelMaximized: false, panel: isNarrowWindow() ? null : state.panel }));
}

/** 열린 dot 옆 칸이라도 최대화한 이슈 패널에 가려져 있으면 보고 있는 대화가 아니다. */
export function isDotDockVisible(state: Pick<UiState, "dotDock" | "panel" | "panelMaximized">, host: string, dotId: string): boolean {
  return state.dotDock?.host === host && state.dotDock.dotId === dotId
    && !state.panelMaximized;
}

/** dot 과의 대화 옆 칸을 닫는다. 쓰던 글과 보내기 허락은 남는다. */
export function closeDot(): void {
  set({ dotDock: null });
}

/**
 * ChatGPT 대화를 옆 칸에 연다 (plan 25). 읽기 전용이다. dot 옆 칸과 같은 자리를 쓰므로 그 옆 칸은 닫는다.
 */
export function showChat(host: string, chatId: string): void {
  set((state) => ({ chatDock: { host, chatId }, dotDock: null, overlay: null, panel: isNarrowWindow() ? null : state.panel }));
}

/** ChatGPT 대화 옆 칸을 닫는다. */
export function closeChat(): void {
  set({ chatDock: null });
}

export const DOTS_CLOUD_ENABLE_WARNING =
  t("session.dotsWarning");

/**
 * dots 클라우드 활성화 플래그와 사이드바의 원격 구역을 함께 켜고 끈다 (plan 25 §3.2). 켜는 명령은 이것 하나이다.
 * 둘 가운데 하나라도 꺼져 있으면 둘 다 켠다. 켤 때만 경고를 보이고 사용자가 확인해야 켠다. 클라우드 호스트는
 * Gateway 를 다시 시작해야 생긴다. 그 전에는 구역을 켜도 보일 호스트가 없다.
 */
export async function toggleDotsCloud(confirm: (message: string) => boolean | Promise<boolean> = (message) => askConfirm(message, t("common.turnOn")), notify: (message: string) => void = toast): Promise<void> {
  set({ overlay: null });
  const enable = !(await window.akra.dots.getEnabled()) || !useUiStore.getState().remoteAgents;
  if (enable && !await confirm(DOTS_CLOUD_ENABLE_WARNING)) return;
  const enabled = await window.akra.dots.setEnabled(enable);
  setRemoteAgents(enabled);
  notify(enabled ? t("session.dotsOn") : t("session.dotsOff"));
}

/**
 * dots 클라우드는 켜져 있는데 원격 구역을 켜거나 끈 적이 없으면 구역을 켠다. 구역이 플래그와 따로 켜지던 때에
 * dots 를 켠 사용자는 구역이 꺼진 채로 남았다. 사용자가 구역을 직접 끈 적이 있으면 그 선택을 따른다.
 */
export async function showRemoteAgentsWhenDotsAreOn(): Promise<void> {
  let chosen: string | null = null;
  try {
    chosen = window.localStorage.getItem(REMOTE_AGENTS_KEY);
  } catch {
    return;
  }
  if (chosen === null && (await window.akra.dots.getEnabled())) {
    setRemoteAgents(true);
  }
}

export function toggleTheme(): void {
  setTheme(useUiStore.getState().theme === "dark" ? "light" : "dark");
}

export function setTheme(choice: ThemeChoice): void {
  try {
    if (choice === "system") window.localStorage.removeItem(THEME_KEY);
    else window.localStorage.setItem(THEME_KEY, choice);
  } catch {
    // 저장하지 못하면 이 창에서만 유지된다.
  }
  showTheme(choice);
}

function showTheme(choice: ThemeChoice): void {
  const current = useUiStore.getState(), theme = themeOf(choice);
  if (choice === current.themeChoice && theme === current.theme) return;
  // 색이 같아도 고른 것이 바뀌면, 그 전에 준비한 변경은 낡은 것이다.
  set({ themeChoice: choice, theme, themeRevision: current.themeRevision + 1 });
}
