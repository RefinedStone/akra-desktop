// 작업하며 본 그림을 한자리에 작게 놓는다. 단계를 하나씩 펼치지 않고 훑어본다.
import { type ReactNode, useContext, useEffect, useMemo, useState } from "react";

import { t } from "../../shared/i18n";
import { Picture } from "../design/Picture";
import { AnswerFilesContext, findWrittenFile } from "./answerFile";
import { AnswerImage } from "./AnswerImage";
import { FileLink } from "./AnswerMedia";
import { type SeenPicture, seenPictures, type StepItem } from "./turnBlocks";

/** 한 번에 그리는 수이다. 그림 하나가 몇 MB 이고, 한 턴에 수백 개일 때도 있다. */
const PICTURES_SHOWN = 24;

/** 단계의 머리 줄(`children`) 옆에 그림을 펼치는 단추를 둔다. 볼 그림이 없으면 머리 줄만 있다. */
export function SeenPictures({ steps, children }: { steps: readonly StepItem[]; children: ReactNode }) {
  const local = useContext(AnswerFilesContext) !== null;
  const [open, setOpen] = useState(false);
  // 파일이 이 PC 에 없는 대화에서는 기록에 든 그림만 보인다.
  const pictures = useMemo(() => seenPictures(steps).filter((picture) => local || "url" in picture), [steps, local]);
  if (pictures.length === 0) return children;
  return (
    <>
      <div className="activity-line">
        {children}
        <button type="button" className="ghost" aria-expanded={open} onClick={() => setOpen(!open)} data-testid="seen-pictures-toggle">{open ? t("conversation.hidePictures") : t("conversation.showPictures")}</button>
      </div>
      {open && <Gallery pictures={pictures} />}
    </>
  );
}

function Gallery({ pictures }: { pictures: readonly SeenPicture[] }) {
  const local = useContext(AnswerFilesContext);
  const [there, setThere] = useState<readonly SeenPicture[] | null>(null);
  const [count, setCount] = useState(PICTURES_SHOWN);
  useEffect(() => {
    let current = true;
    void Promise.all(pictures.map(async (picture) => "url" in picture || (local && await findWrittenFile(local, picture.path)) ? [picture] : []))
      .then((found) => { if (current) setThere(found.flat()); });
    return () => { current = false; };
  }, [pictures, local]);
  if (!there) return null;
  const gone = pictures.length - there.length;
  return (
    <div className="seen-pictures" data-picture-group data-testid="seen-pictures">
      {there.slice(0, count).map((picture) => "url" in picture ? <Picture key={picture.id} url={picture.url} alt={picture.name} testId="seen-picture" />
        : local && <AnswerImage key={picture.id} folder={local.folder} files={local.files} path={picture.path} alt={picture.name}>
          <FileLink folder={local.folder} files={local.files} file={{ path: picture.path, line: null }}>{picture.name}</FileLink>
        </AnswerImage>)}
      {there.length > count && <button type="button" className="ghost" onClick={() => setCount(count + PICTURES_SHOWN)}>{t("conversation.morePictures", { count: there.length - count })}</button>}
      {gone > 0 && <p className="muted">{t("conversation.picturesGone", { count: gone })}</p>}
    </div>
  );
}
