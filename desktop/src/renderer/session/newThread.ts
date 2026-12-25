// "새 스레드" 가 고르는 폴더이다. 대화를 보다가 누르면 그 대화의 폴더, 앱을 다시 열면 마지막으로 시작한 폴더이다.
import { hasImages } from "../conversation/imageAttachments";
import { isIsolatedSpace, projectSections } from "../sidebar/threadStatus";
import { openThreadCwd, useDesktopStore } from "./desktopStore";
import { HOME_DRAFT, showHome, useUiStore } from "./uiStore";

const LAST_FOLDER_KEY = "akra:new-thread:folder";

/** 지운 폴더(병합한 워크트리 등)는 고르지 않는다: Codex 는 없는 폴더에도 스레드를 만든다. */
async function chooseIfExists(cwd: string | null): Promise<void> {
  const { homeCwd } = useUiStore.getState();
  if (cwd && cwd !== homeCwd && await window.akra.folderExists(cwd) && useUiStore.getState().homeCwd === homeCwd) useUiStore.setState({ homeCwd: cwd });
}

/** 열린 대화의 폴더이다. 다른 대화의 격리 공간에서는 시작하지 않으므로 그 저장소의 폴더를 쓴다. */
export function openThreadFolder(): string | null {
  const state = useDesktopStore.getState();
  const cwd = openThreadCwd(state);
  if (!cwd || !isIsolatedSpace(cwd)) return cwd;
  return projectSections(state.folders).find(({ members }) => members.includes(cwd))?.startCwd ?? null;
}

/** 새 스레드 화면을 연다. 쓰던 글이 있으면 그 글에 고른 폴더를 바꾸지 않는다. */
export function openNewThread(): void {
  const { view, homeCwd, drafts } = useUiStore.getState();
  const writing = homeCwd !== null && (!!drafts[HOME_DRAFT]?.trim() || hasImages(HOME_DRAFT));
  showHome();
  if (view === "thread" && !writing) void chooseIfExists(openThreadFolder());
}

/** 스레드를 시작한 폴더를 기억한다. 저장하지 못하면 다음에 다시 고른다. */
export function rememberFolder(cwd: string): void {
  try { localStorage.setItem(LAST_FOLDER_KEY, cwd); } catch { /* 이 실행에서만 쓴다. */ }
}

export function restoreFolder(): void {
  try { void chooseIfExists(localStorage.getItem(LAST_FOLDER_KEY)); } catch { /* 저장 공간을 읽지 못하면 사용자가 고른다. */ }
}
