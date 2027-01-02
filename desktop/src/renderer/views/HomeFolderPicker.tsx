import { useEffect, useState } from "react";

import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { Picker } from "../design/Picker";
import { useUiStore } from "../session/uiStore";
import { usePcThreads } from "../sidebar/pcThreads";
import { folderName, isIsolatedSpace, isProjectless } from "../sidebar/threadStatus";

const CHOOSE_FOLDER = t("views.chooseFolder");
/** 폴더의 이름이 먼저 보인다. 자리가 없으면 뒤의 경로만 줄인다. */
const folderLabel = (option: string) => option === CHOOSE_FOLDER ? option
  : <><span className="picker-name">{folderName(option)}</span><span className="picker-path">{option}</span></>;

/** 지워진 폴더(병합한 워크트리 등)이다. Codex 는 없는 폴더에도 스레드를 만들고, 그 스레드의 명령은 모두 실패한다. */
function useMissingFolders(cwds: readonly string[]): ReadonlySet<string> {
  const [missing, setMissing] = useState<ReadonlySet<string>>(new Set());
  // 스레드가 끝날 때마다 바뀌는 순서로는 다시 읽지 않는다.
  const key = JSON.stringify([...cwds].sort());
  useEffect(() => {
    let current = true, running = false, again = false;
    // 하나씩 묻고, 도는 동안에는 새로 시작하지 않는다. 끊긴 네트워크의 폴더를 겹쳐 물어 main 의 파일 읽기를 막지 않는다.
    const check = async () => {
      again = running;
      if (running) return;
      running = true;
      do {
        again = false;
        for (const cwd of JSON.parse(key) as string[]) {
          const exists = await window.akra.folderExists(cwd);
          if (!current) return;
          setMissing((known) => known.has(cwd) !== exists ? known : new Set(exists ? [...known].filter((item) => item !== cwd) : [...known, cwd]));
        }
      } while (again);
      running = false;
    };
    const start = () => void check();
    start();
    // 다른 앱에서 폴더를 지우거나 되돌리고 왔을 수 있다.
    window.addEventListener("focus", start);
    return () => { current = false; window.removeEventListener("focus", start); };
  }, [key]);
  return missing;
}

export function useMissingFolder(cwd: string | null): boolean {
  const missing = useMissingFolders(cwd === null ? [] : [cwd]);
  return cwd !== null && missing.has(cwd);
}

type ChooseFolder = () => Promise<string | null>;

export function chooseHomeFolder(onChooseFolder: ChooseFolder): void {
  void onChooseFolder().then((cwd) => cwd && useUiStore.setState({ homeCwd: cwd }));
}

/** 새 대화와 Akra 가 함께 쓰는 폴더를 고른다. */
export function HomeFolderPicker({ cwd, onChooseFolder }: { readonly cwd: string | null; readonly onChooseFolder: ChooseFolder }) {
  const { folders } = usePcThreads();
  const usedFolders = folders.map((folder) => folder.cwd).filter((used) => !isIsolatedSpace(used) && !isProjectless(used));
  const gone = useMissingFolders(usedFolders);
  const options = [...new Set([...(cwd ? [cwd] : []), ...usedFolders.filter((used) => !gone.has(used))])];
  const choose = (value: string) => value === CHOOSE_FOLDER ? chooseHomeFolder(onChooseFolder) : useUiStore.setState({ homeCwd: value });
  return <Picker icon={<Icon name="folder" size={12} />} value={cwd ?? CHOOSE_FOLDER} options={options} onChange={choose} label={folderLabel} search={t("views.findFolder")} last={CHOOSE_FOLDER} />;
}
