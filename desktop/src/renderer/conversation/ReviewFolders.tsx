// 대화가 바꾼 다른 저장소이다. 모델은 대화의 작업 폴더가 아니라 따로 만든 작업 트리에서 자주 일한다.
import { useEffect, useMemo, useState } from "react";

import type { AkraBridge } from "../../shared/bridge";
import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { useLocalStore } from "../session/localConversation";
import { openReview } from "../session/uiStore";
import { folderName } from "../sidebar/threadStatus";
import { changedFolders, otherRepositories } from "./reviewRepositories";

/** 볼 폴더를 고른다. 대화가 다른 저장소를 바꾸었을 때만 있다. */
export function ReviewFolders({ git, own, shown }: { git: Pick<AkraBridge, "gitRoots">; /** 대화의 작업 폴더이다. */ own: string; shown: string }) {
  const useStore = useLocalStore();
  const threadId = useStore((state) => state.openThreadId);
  const turns = useStore((state) => state.transcript?.turns);
  const asked = useMemo(() => JSON.stringify(turns ? changedFolders(turns, own) : []), [turns, own]);
  const [others, setOthers] = useState<readonly string[]>([]);
  useEffect(() => {
    let live = true;
    otherRepositories(git, own, JSON.parse(asked) as string[]).then((found) => { if (live) setOthers(found); }, () => undefined);
    return () => { live = false; };
  }, [git, own, asked]);
  // 앞의 턴에서 고른 폴더는 그 턴을 아직 읽지 않아도 남는다.
  const folders = [own, ...new Set(shown === own ? others : [...others, shown])];
  if (folders.length === 1 || !threadId) return null;
  return (
    <div className="review-row review-folders" role="group" aria-label={t("conversation.changedFolders")} data-testid="review-folders">
      <Icon name="folder" size={13} />
      {folders.map((folder) => (
        <button key={folder} type="button" className={folder === shown ? "chip-button selected" : "chip-button"} aria-pressed={folder === shown}
          title={folder === own ? t("conversation.ownFolder", { folder }) : folder} data-testid="review-folder"
          onClick={() => openReview(folder === own ? null : { threadId, folder })}>{folderName(folder)}</button>
      ))}
    </div>
  );
}
