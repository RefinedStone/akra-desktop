// "새 스레드" 가 고르는 폴더와 작업 위치이다. 대화를 보다가 누르면 그 대화의 폴더, 앱을 다시 열면 마지막에 고른 폴더이다.
import { hasImages } from "../conversation/imageAttachments";
import { isIsolatedSpace, projectSections } from "../sidebar/threadStatus";
import { useDesktopStore } from "./desktopStore";
import { localThreadCwd, showsLocalConversation } from "./localConversation";
import { HOME_DRAFT, type HomeBase, showHome, useUiStore } from "./uiStore";

const FOLDER_KEY = "akra:new-thread:folder";
const PLACE_KEY = "akra:new-thread:place";

/** 지운 폴더(병합한 워크트리 등)는 고르지 않는다: Codex 는 없는 폴더에도 스레드를 만든다. 확인하는 동안 사정이 바뀌었으면 그대로 둔다. */
async function chooseIfExists(cwd: string | null, wanted: () => boolean): Promise<void> {
  if (cwd && await window.akra.folderExists(cwd) && wanted()) useUiStore.setState({ homeCwd: cwd });
}

/** 고른 폴더가 있고 그 폴더에서 할 일을 쓰고 있는지이다. */
function writing(): boolean {
  const { homeCwd, drafts } = useUiStore.getState();
  return homeCwd !== null && (!!drafts[HOME_DRAFT]?.trim() || hasImages(HOME_DRAFT));
}

/** 열린 대화의 폴더이다. 다른 대화의 격리 공간에서는 시작하지 않으므로 그 저장소의 폴더를 쓴다. */
export function openThreadFolder(): string | null {
  const cwd = localThreadCwd();
  if (!cwd || !isIsolatedSpace(cwd)) return cwd;
  return projectSections(useDesktopStore.getState().folders).find(({ members }) => members.includes(cwd))?.startCwd ?? null;
}

/**
 * 새 스레드 화면을 연다. 쓰던 글이 있으면 그 글에 고른 폴더를 바꾸지 않는다.
 * 대화를 보관하고 부르는 곳은 보관하기 전의 `folder` 를 준다: 보관하면 격리 공간의 저장소를 찾을 수 없다.
 */
export function openNewThread(folder: string | null = openThreadFolder()): void {
  const { homeCwd, ...shown } = useUiStore.getState();
  showHome();
  if (!showsLocalConversation(shown) || writing()) return;
  const { navigationRevision } = useUiStore.getState();
  void chooseIfExists(folder, () => {
    const now = useUiStore.getState();
    return now.navigationRevision === navigationRevision && now.homeCwd === homeCwd && !writing();
  });
}

/** 고른 폴더와 작업 위치를 기억하고, 앱을 다시 열면 고른다. 보내지 않은 글도 저장되므로 글이 시작할 곳과 함께 돌아온다. */
export function keepPlace(): () => void {
  try {
    void chooseIfExists(localStorage.getItem(FOLDER_KEY), () => useUiStore.getState().homeCwd === null);
    const { isolated, base } = JSON.parse(localStorage.getItem(PLACE_KEY) ?? "{}") as { isolated?: boolean; base?: HomeBase | null };
    if (isolated) useUiStore.setState({ homeWorkspaceMode: "isolated", homeBase: base ?? null });
  } catch { /* 읽지 못하면 사용자가 고른다. */ }
  return useUiStore.subscribe(({ homeCwd, homeWorkspaceMode, homeBase }, before) => {
    try {
      if (homeCwd && homeCwd !== before.homeCwd) localStorage.setItem(FOLDER_KEY, homeCwd);
      if (homeWorkspaceMode !== before.homeWorkspaceMode || homeBase !== before.homeBase) localStorage.setItem(PLACE_KEY, JSON.stringify({ isolated: homeWorkspaceMode === "isolated", base: homeBase }));
    } catch { /* 저장하지 못하면 다음에 다시 고른다. */ }
  });
}
