// 파일이 이 PC 에 있는 대화이다. Claude Code 는 원격 host 로 붙지만 이 PC 의 작업 폴더에서 실행한다 (plan 17 R7).
// 다른 원격 host 의 경로는 이 PC 의 경로가 아니다: 이 PC 의 변경, 그래프, 터미널로 열지 않는다.
import { CLAUDE_HOST } from "./desktopSession";
import { type DesktopStore, openThreadCwd, remoteHostStore, useDesktopStore } from "./desktopStore";
import { type UiState, useUiStore } from "./uiStore";

export const hasLocalFiles = (sourceHost: string | null): boolean => sourceHost === null || sourceHost === CLAUDE_HOST;

export const showsClaude = ({ view, remoteHost }: Pick<UiState, "view" | "remoteHost">) => view === "remote" && remoteHost === CLAUDE_HOST;
export const showsLocalConversation = (state: Pick<UiState, "view" | "remoteHost">): boolean => state.view === "thread" || showsClaude(state);

export const localStoreOf = (ui: Pick<UiState, "view" | "remoteHost">): DesktopStore => showsClaude(ui) ? remoteHostStore(CLAUDE_HOST) : useDesktopStore;

/** 화면에 있는 이 PC 의 대화가 사는 저장소이다. 대화가 화면에 없으면 마지막 Codex 대화의 저장소이다. */
export function useLocalStore(): DesktopStore {
  return useUiStore(localStoreOf);
}

/** 화면에 있는 이 PC 의 대화의 폴더이다. 대화가 화면에 없으면 마지막 Codex 대화의 폴더이다. */
export const localThreadCwd = (): string | null => openThreadCwd(localStoreOf(useUiStore.getState()).getState());

/** 화면의 작업 폴더이다. 새 스레드 화면에서는 고른 폴더, 대화에서는 그 대화의 폴더이다. */
export function useShownFolder(): string | null {
  const chosen = useUiStore(({ view, homeCwd }) => view === "home" ? homeCwd : null);
  const own = useLocalStore()(openThreadCwd);
  return chosen ?? own;
}
