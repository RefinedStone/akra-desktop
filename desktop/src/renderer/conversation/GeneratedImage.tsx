// 모델이 만든 그림이다. 그림은 아이템에 base64 로 들어 있으므로 파일이 없거나 다른 PC 에서 만든 것도 그린다.
import { useContext, useMemo } from "react";

import { t } from "../../shared/i18n";
import type { TurnStatus } from "../../shared/protocol/generated/v2/TurnStatus";
import { Picture, type PictureSize } from "../design/Picture";
import { AnswerFilesContext } from "./answerFile";
import { AnswerImage } from "./AnswerImage";
import type { ThreadImageRef } from "../session/turnPages";
import { SavedImage } from "./SavedImage";
import type { GeneratedImageItem } from "./turnBlocks";

/** PNG 의 머리에 적힌 크기이다. 그리기 전에 자리를 잡는 데 쓴다. */
export function pngSize(base64: string): PictureSize | undefined {
  const head = Uint8Array.from(atob(base64.slice(0, 32)), (character) => character.charCodeAt(0));
  if (head.length < 24 || head[0] !== 0x89 || head[1] !== 0x50) return undefined;
  const view = new DataView(head.buffer);
  return { width: view.getUint32(16), height: view.getUint32(20) };
}

export function GeneratedImage({ item, turnStatus }: { item: GeneratedImageItem; turnStatus: TurnStatus }) {
  const local = useContext(AnswerFilesContext);
  const data = "result" in item ? item.result : "";
  const image = useMemo(() => {
    // 형식은 브라우저가 내용에서 읽는다.
    try { return data ? { url: `data:image/png;base64,${data}`, size: pngSize(data) } : null; } catch { return null; }
  }, [data]);
  const path = item.savedPath;
  const reveal = local && path ? () => local.files.open(local.folder, { path, line: null }) : undefined;
  if (image) return <Picture url={image.url} alt={t("conversation.madePicture")} size={image.size} path={path} testId="generated-image" onReveal={reveal} />;
  // 그림 대신 서버의 번호만 있는 아이템이다. 이 PC 에 저장한 파일이 있으면 그것을 그린다.
  const missing = <p className="muted">{t("conversation.madePictureMissing")}</p>;
  const saved = local && path ? <AnswerImage folder={local.folder} files={local.files} path={path} alt={t("conversation.madePicture")}>{missing}</AnswerImage> : null;
  const { imageRef } = item as { imageRef?: ThreadImageRef };
  if (imageRef) return <SavedImage image={imageRef} path={path} onReveal={reveal}>{saved ?? missing}</SavedImage>;
  if (saved) return saved;
  if (item.failure?.type === "usageLimitExceeded") return <p className="muted">{t("conversation.madePictureLimit")}</p>;
  if (item.status === "completed") return missing;
  if (item.status === "failed" || turnStatus !== "inProgress") return <p className="muted">{t("conversation.madePictureFailed")}</p>;
  return <p className="muted"><span className="spinner" /> {t("conversation.makingPicture")}</p>;
}
