// 답이 코드로 적은 파일 이름이다 (`src/app.ts:12`). Claude 는 파일을 링크가 아니라 코드로 적는다. 그 파일이 이 PC 에 있을 때만
// 링크가 된다.
import { type ReactNode, useContext, useEffect, useState } from "react";

import { FileLink } from "./AnswerMedia";
import { AnswerFilesContext, findWrittenFile, writtenFile } from "./answerFile";

export function AnswerCode({ children }: { children?: ReactNode }) {
  const local = useContext(AnswerFilesContext);
  const written = local && typeof children === "string" ? writtenFile(children) : null;
  const name = written?.path;
  const [found, setFound] = useState<{ name: string; path: string } | null>(null);
  useEffect(() => {
    if (!local || !name) return;
    let shown = true;
    void findWrittenFile(local, name).then((path) => { if (shown) setFound(path === null ? null : { name, path }); });
    return () => { shown = false; };
  }, [local, name]);

  const code = <code>{children}</code>;
  if (!local || !written || found?.name !== name) return code;
  return <FileLink folder={local.folder} files={local.files} file={{ path: found!.path, line: written.line }}>{code}</FileLink>;
}
