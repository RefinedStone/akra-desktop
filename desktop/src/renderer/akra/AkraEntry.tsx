import type { EngineSettingsController } from "../views/engineSettings";
import { useSyncExternalStore, type ReactNode } from "react";

import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { showHome, useUiStore } from "../session/uiStore";
import { useDesktopStore } from "../session/desktopStore";
import { HomeFolderPicker } from "../views/HomeFolderPicker";
import { useAkraSurface } from "./akraSurface";
import { AkraWorkspace, hasHandedBuild } from "./AkraWorkspace";

export function useAkraOpened(): boolean {
  const revision = useUiStore((state) => state.navigationRevision);
  return useAkraSurface((state) => state.source !== null && state.openedAt === revision);
}

const idle = () => () => {};

export function useAkraBuild(workspace: string | null): boolean {
  const opened = useAkraOpened();
  const source = useAkraSurface(state => opened ? state.source : null);
  return useSyncExternalStore(source?.subscribe ?? idle, () => {
    if (!workspace || !source) return false;
    const snapshot = source.getSnapshot();
    return !snapshot.projects && snapshot.works.some(view => hasHandedBuild(view, workspace));
  });
}

/** No setting, global window hook, real RPC, or default-on switch. C7 opts in by binding a source. */
export function AkraEntry() {
  const source = useAkraSurface((state) => state.source);
  const opened = useAkraOpened();
  if (!source) return null;
  return <button type="button" className={opened ? "nav-item selected" : "nav-item"} aria-pressed={opened}
    data-testid="akra-open" onClick={() => {
      showHome();
      useAkraSurface.setState({ openedAt: useUiStore.getState().navigationRevision });
    }}><Icon name="message" /><span>{t("akra.name")}</span></button>;
}

export function AkraMain({ children, engineSettings, workspace, onChooseFolder, onStartParallel, onRefresh }: { engineSettings?: EngineSettingsController; onRefresh(): Promise<void>; onStartParallel(workspace: string): Promise<void>; children: ReactNode; workspace: string | null; onChooseFolder: () => Promise<string | null> }) {
  const source = useAkraSurface((state) => state.source);
  const opened = useAkraOpened();
  const kernel = useDesktopStore(state => state.kernel);
  return source && opened ? <AkraWorkspace engineSettings={engineSettings} source={source} workspace={workspace}
    parallel={{ kernel, start: onStartParallel, refresh: onRefresh }} picker={<HomeFolderPicker cwd={workspace} onChooseFolder={onChooseFolder} />} /> : children;
}
