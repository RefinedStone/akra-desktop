// 답이 코드로 적은 파일 이름(`src/app.ts:12`)과 커밋(`1a2b3c4`), 글에 적은 `#4420` 이다. 모델은 이것을 링크로 적지 않을 때가 많다.
// 그 파일이나 커밋이 이 PC 에 있을 때, 번호는 작업 폴더의 저장소가 GitHub 에 있을 때만 링크가 된다.
import { type ReactNode, useContext, useEffect, useState } from "react";

import { t } from "../../shared/i18n";
import { requestAkraReference } from "./akraReferenceLink";
import { FileLink } from "./AnswerMedia";
import { AnswerFilesContext, findWrittenFile, writtenCommit, writtenFile } from "./answerFile";

/** 적힌 이름이 가리키는 것이다. 아직 모르거나 없으면 null 이다. */
function useWritten(name: string | null): string | null {
  const local = useContext(AnswerFilesContext);
  const folder = local?.folder, files = local?.files, moment = local?.moment;
  const [found, setFound] = useState<{ name: string; path: string } | null>(null);
  useEffect(() => {
    if (!folder || !files || !name) return;
    let shown = true;
    void findWrittenFile({ folder, files, moment }, name).then((path) => { if (shown) setFound(path === null ? null : { name, path }); });
    return () => { shown = false; };
  }, [folder, files, moment, name]);
  return local && found?.name === name ? found.path : null;
}

export function AnswerCode({ children }: { children?: ReactNode }) {
  const local = useContext(AnswerFilesContext);
  const text = local && typeof children === "string" ? children : "";
  const commit = local?.commits ? writtenCommit(text) : null, written = writtenFile(text);
  const found = useWritten(commit ?? written?.path ?? null);

  const code = <code>{children}</code>;
  if (!local || found === null) return code;
  if (commit) return <a href="#" title={t("conversation.showCommit")} data-testid="answer-commit" onClick={(event) => { event.preventDefault(); requestAkraReference({ kind: "commit", sha: found }); }}>{code}</a>;
  return <FileLink folder={local.folder} files={local.files} file={{ path: found, line: written?.line ?? null }}>{code}</FileLink>;
}

export function AnswerNumber({ number, children }: { number: string; children: ReactNode }) {
  const url = useWritten(number);
  return url ? <a href={url} target="_blank" rel="noreferrer" title={url} data-testid="answer-number">{children}</a> : <>{children}</>;
}
