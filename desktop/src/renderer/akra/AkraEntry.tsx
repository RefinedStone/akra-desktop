import type { ReactNode } from "react";

import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { showHome, useUiStore } from "../session/uiStore";
import { HomeFolderPicker } from "../views/HomeFolderPicker";
import { useAkraSurface } from "./akraSurface";
import { AkraWorkspace } from "./AkraWorkspace";

export function useAkraOpened(): boolean {
  const revision = useUiStore((state) => state.navigationRevision);
  return useAkraSurface((state) => state.source !== null && state.openedAt === revision);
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

export function AkraMain({ children, workspace, onChooseFolder }: { children: ReactNode; workspace: string | null; onChooseFolder: () => Promise<string | null> }) {
  const source = useAkraSurface((state) => state.source);
  const opened = useAkraOpened();
  return source && opened ? <AkraWorkspace source={source} workspace={workspace}
    picker={<HomeFolderPicker cwd={workspace} onChooseFolder={onChooseFolder} />} /> : children;
}
