// 답의 그림, 영상, 소리 링크이다. 누르면 창 크기로 본다. 앱이 읽지 못하는 파일은 다른 파일처럼 연다.
import { type ReactNode, useState } from "react";

import { isMedia } from "../../shared/answerMedia";
import { t } from "../../shared/i18n";
import { LargeView } from "../design/Picture";
import type { AnswerFile, AnswerFiles } from "./answerFile";

const isViewable = (path: string): boolean => isMedia(path) || /\.(png|jpe?g|gif|webp)$/i.test(path);

/** 이 PC 의 파일을 여는 링크이다. 모델이 적은 주소를 `href` 에 넣지 않는다. 경로는 `data-file` 이 갖고, 여는 일은 main 이 확인하고 한다. */
export function FileLink({ folder, files, file, children }: { folder: string; files: AnswerFiles; file: AnswerFile; children: ReactNode }) {
  if (isViewable(file.path)) return <AnswerMedia folder={folder} files={files} path={file.path}>{children}</AnswerMedia>;
  return <a href="#" title={file.line ? `${file.path}:${file.line}` : file.path} data-file={file.path} data-testid="answer-file" onClick={(event) => { event.preventDefault(); files.open(folder, file); }}>{children}</a>;
}

function AnswerMedia({ folder, files, path, children }: { folder: string; files: AnswerFiles; path: string; children: ReactNode }) {
  const [url, setUrl] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const reveal = () => files.open(folder, { path, line: null });
  const view = () => {
    setFailed(false);
    (isMedia(path) ? files.mediaUrl(folder, path) : files.readImage(folder, path)).then(setUrl, reveal);
  };
  const name = path.split(/[\\/]/).at(-1)!;
  return (
    <>
      <a href="#" title={path} data-file={path} data-testid="answer-file" onClick={(event) => { event.preventDefault(); view(); }}>{children}</a>
      {url && (
        <LargeView alt={name} path={path} onReveal={reveal} onClose={() => setUrl(null)}>
          {!isMedia(path) ? <img src={url} alt={name} />
            : failed ? <p role="alert">{t("conversation.cannotPlay")}</p>
              : <video src={url} controls controlsList="nodownload" autoPlay aria-label={name} onError={() => setFailed(true)} data-testid="answer-video" />}
        </LargeView>
      )}
    </>
  );
}
