// 열린 스레드의 관련 문서 패널이다 (plan 22). 답이 가리킨 이 PC 의 파일과 스레드에 나온 외부 문서를 종류별로 보여 준다.
// 목록은 App 이 스레드를 열 때와 턴이 끝날 때 읽는다. 링크는 기본 브라우저로 열린다 (main 의 창 열기 처리).
// 이 스레드가 읽은 뒤에 바뀐 문서는 "바뀜"을 보인다. 사용자가 그 문서를 열면 표시가 사라진다.
import { useMemo, useState } from "react";

import { t } from "../../shared/i18n";
import type { AnswerFiles } from "../conversation/answerFile";
import { FileLink } from "../conversation/AnswerMedia";
import { isRemoteExecution } from "../session/akraExecution";
import { useConversationStore } from "../session/desktopStore";
import { filesByKind, threadFiles } from "./threadFiles";
import { groupByKind, kindLabel, sourceLabel, type ThreadDocument, type ThreadDocumentsState } from "./threadDocuments";

/** 답이 가리킨 파일이다. `files` 가 없으면 파일이 이 PC 에 없는 대화이다. */
function ThreadFiles({ files, written, onLoadOlder }: { files: AnswerFiles | undefined; written: ReadonlyMap<string, string>; onLoadOlder(): Promise<unknown> }) {
  const transcript = useConversationStore((state) => state.transcript);
  const [reading, setReading] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const folder = files && transcript && !isRemoteExecution(transcript.execution) ? transcript.cwd : null;
  const turns = transcript?.turns;
  const groups = useMemo(() => folder !== null && turns ? filesByKind(threadFiles(turns, folder, written)) : [], [turns, folder, written]);
  if (!files || folder === null) return null;
  const readOlder = () => {
    setReading(true);
    setFailure(null);
    onLoadOlder().catch((error: unknown) => setFailure(error instanceof Error ? error.message : String(error))).finally(() => setReading(false));
  };
  return (
    <>
      {groups.map((group) => (
        <section key={group.name} className="work-section" data-testid="thread-files">
          <h3>{group.name} ({group.files.length})</h3>
          <ul>
            {group.files.map(({ file, label, place }) => (
              <li key={file.path} className="work-item thread-file" data-testid="thread-file">
                <FileLink folder={folder} files={files} file={file}>{label}</FileLink>
                <span className="muted" title={file.path}>{place}</span>
              </li>
            ))}
          </ul>
        </section>
      ))}
      {transcript?.olderTurnsCursor && (
        <div className="work-section">
          <button type="button" disabled={reading} onClick={readOlder} data-testid="thread-files-older">
            {reading ? t("common.loading") : failure ? t("work.unreadRetry") : t("work.moreFiles")}
          </button>
          {failure && <p className="error" role="alert">{failure}</p>}
        </div>
      )}
    </>
  );
}

export function DocumentsPanel({ state, files, written, onLoadOlder, onRefresh, onOpenChanged }: {
  state: ThreadDocumentsState;
  files: AnswerFiles | undefined;
  written: ReadonlyMap<string, string>;
  onLoadOlder(): Promise<unknown>;
  onRefresh(): void;
  onOpenChanged(document: ThreadDocument): void;
}) {
  const threadId = useConversationStore((state) => state.transcript?.threadId);
  return (
    <aside className="work-panel" data-testid="documents-panel">
      <div className="work-header">
        <strong>{t("work.relatedDocuments")}</strong>
        <span className="muted">{t("work.documentsHint")}</span>
        <span className="work-actions">
          <button type="button" onClick={onRefresh} disabled={state.phase === "idle" || state.phase === "loading"} data-testid="documents-refresh">
            {state.phase === "loading" ? t("common.loading") : t("common.refresh")}
          </button>
        </span>
      </div>
      <div className="work-scroll">
      <ThreadFiles key={threadId} files={files} written={written} onLoadOlder={onLoadOlder} />
      {state.phase === "idle" && <p className="muted work-section">{threadId ? t("work.documentsNotSearched") : t("work.documentsOpenThread")}</p>}
      {state.phase === "failed" && (
        <div className="error work-section" data-testid="documents-error">
          {state.message}
        </div>
      )}
      {state.phase === "loaded" && (
        <>
          {state.documents.length === 0 && <p className="muted work-section">{state.empty ?? t("work.documentsNone")}</p>}
          {groupByKind(state.documents).map((group) => (
            <section key={group.kind} className="work-section" data-testid="documents-group">
              <h3>
                {kindLabel(group.kind)} ({group.documents.length})
              </h3>
              <ul>
                {group.documents.map((document) => (
                  <li key={`${document.kind}:${document.key}`} className="work-item" data-testid="documents-item">
                    <a
                      className="work-link"
                      href={document.url}
                      target="_blank"
                      rel="noreferrer"
                      title={document.url}
                      onClick={() => document.changed && onOpenChanged(document)}
                      // 가운데 버튼도 문서를 연다. click 사건이 아니다.
                      onAuxClick={(event) => event.button === 1 && document.changed && onOpenChanged(document)}
                    >
                      {document.title}
                    </a>
                    {(document.changed || document.source) && <div className="work-meta">
                      {document.changed && (
                        <span className="work-badge work-changed" data-testid="documents-changed" title={t("work.documentChanged")}>
                          {t("work.changed")}
                        </span>
                      )}
                      {document.source && <span className="muted">{t("work.firstMention", { source: sourceLabel(document.source) })}</span>}
                    </div>}
                  </li>
                ))}
              </ul>
            </section>
          ))}
        </>
      )}
      </div>
    </aside>
  );
}
