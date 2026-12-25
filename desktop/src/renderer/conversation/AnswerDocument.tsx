// 답이 가리키는 이 PC 의 마크다운 문서이다. 문서 패널에 그리므로 읽으면서 다음 말을 쓸 수 있다. 원시 HTML 은 그리지 않는다.
import { useEffect, useState } from "react";

import { Icon } from "../design/icons";
import { useConversationStore } from "../session/desktopStore";
import { type AnswerFiles, AnswerFilesContext, documentText, fullPath } from "./answerFile";
import { Markdown } from "./Markdown";
import { isTurnInProgress } from "./transcript";

/** 턴이 시작하거나 끝나면 글과 그림을 다시 읽는다: 모델이 고쳤을 수 있다. 읽는 동안 앞의 글과 스크롤 자리는 그대로이다. */
export function AnswerDocument({ folder, path, files, onClose }: { folder: string; path: string; files: AnswerFiles; onClose(): void }) {
  const revision = useConversationStore((state) => isTurnInProgress(state.transcript));
  const [text, setText] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    files.readDocument(folder, path).then(
      (next) => { if (current) { setText(documentText(next)); setError(null); } },
      (failure: unknown) => { if (current) setError(failure instanceof Error ? failure.message : String(failure)); },
    );
    return () => { current = false; };
  }, [files, folder, path, revision]);
  const full = fullPath(folder, path);
  const place = full.replace(/[\\/][^\\/]*$/, "");
  return (
    <aside className="answer-document" aria-label={`문서 ${full}`} data-testid="answer-document">
      <header>
        <button type="button" className="icon-button" title="관련 문서 목록" onClick={onClose} data-testid="answer-document-close"><Icon name="chevronLeft" /></button>
        <strong title={full}>{full.split(/[\\/]/).at(-1)}</strong>
        <button type="button" className="ghost" onClick={() => files.edit(folder, path)} data-testid="answer-document-edit">편집기에서 열기</button>
      </header>
      {error && <p className="error" role="alert">{error}</p>}
      {/* 문서 안의 링크와 그림은 문서의 폴더에서 시작한다. */}
      <AnswerFilesContext.Provider value={{ folder: place, files, revision }}>
        <div className="answer-document-text" tabIndex={0}>{text !== null && <Markdown text={text} internalLinks={false} />}</div>
      </AnswerFilesContext.Provider>
    </aside>
  );
}
