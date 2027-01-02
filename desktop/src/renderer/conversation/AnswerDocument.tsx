// 답이 가리키는 이 PC 의 마크다운 문서이다. 문서 패널에 그리므로 읽으면서 다음 말을 쓸 수 있다. 원시 HTML 은 그리지 않는다.
import { type KeyboardEvent, useEffect, useLayoutEffect, useRef, useState } from "react";

import { commandForKey } from "../../shared/commands";
import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import { useReturnFocus } from "../design/useReturnFocus";
import { useConversationStore } from "../session/desktopStore";
import { MOD_KEY, showDocument, type ShownDocument, toast } from "../session/uiStore";
import { type AnswerFiles, AnswerFilesContext, documentText, folderOf, fullPath, headingIndex } from "./answerFile";
import { DocumentFind } from "./DocumentFind";
import { rememberPlace, returnToPlace } from "./documentPlace";
import { Markdown } from "./Markdown";
import { turnMoment } from "./transcript";

const nameOf = (path: string) => path.split(/[\\/]/).at(-1)!;

/** 제목으로 간 문서이다. 탭을 옮겼다 돌아오면 제목이 아니라 읽던 자리로 간다. */
const arrived = new WeakSet<ShownDocument>();

function goToHeading(shown: ShownDocument, box: HTMLElement): boolean {
  if (shown.heading === undefined || arrived.has(shown)) return false;
  arrived.add(shown);
  const headings = [...box.querySelectorAll("h1, h2, h3, h4, h5, h6")];
  const heading = headings[headingIndex(headings.map(({ textContent }) => textContent), shown.heading)];
  if (!heading) toast(t("conversation.noHeading", { heading: shown.heading }));
  heading?.scrollIntoView({ block: "start" });
  return heading !== undefined;
}

/** 턴이 시작하거나 끝나거나 다른 앱에서 돌아오면 글과 그림을 다시 읽는다: 모델이나 사람이 고쳤을 수 있다. 읽는 동안 앞의 글과 스크롤 자리는 그대로이다. */
export function AnswerDocument({ document: shown, files }: { document: ShownDocument; files: AnswerFiles }) {
  const { folder, path, from } = shown;
  const moment = useConversationStore((state) => turnMoment(state.transcript));
  const [returns, setReturns] = useState(0);
  useEffect(() => {
    const returned = () => setReturns((count) => count + 1);
    window.addEventListener("focus", returned);
    return () => window.removeEventListener("focus", returned);
  }, []);
  const revision = `${moment} ${returns}`;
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
  const textRef = useRef<HTMLDivElement>(null);
  const drawn = text !== null;
  useLayoutEffect(() => {
    const box = textRef.current;
    if (!drawn || !box) return;
    if (!goToHeading(shown, box)) returnToPlace(full, box);
    return () => rememberPlace(full, box);
  }, [drawn, full, shown]);
  // 연 문서에 포커스를 둔다: 글쇠로 내리고, 찾기도 이 문서에서 한다. 글을 쓰는 중이면 그대로 둔다.
  useReturnFocus(true);
  useEffect(() => {
    if (!document.activeElement?.matches("input, textarea")) textRef.current?.focus({ preventScroll: true });
  }, []);
  const [finding, setFinding] = useState(false);
  useReturnFocus(finding, textRef);
  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    // 크게 본 그림에서 누른 글쇠도 여기로 온다. 그 창은 문서의 밖에 있다.
    if (!event.currentTarget.contains(event.target as Node)) return;
    const mod = event.ctrlKey || event.metaKey;
    const find = !event.altKey && (mod ? !event.shiftKey && commandForKey(event.code) === "find" : event.key === "F3" && !finding);
    if (!find && !(finding && event.key === "Escape")) return;
    // 창의 단축키는 대화에서 찾고, Esc 로 대화의 찾기를 닫는다.
    event.preventDefault();
    event.stopPropagation();
    setFinding(find);
    if (find) event.currentTarget.querySelector<HTMLInputElement>("[data-document-find-input]")?.select();
  };
  return (
    <aside className="answer-document" aria-label={t("conversation.document", { path: full })} data-testid="answer-document" onKeyDown={onKeyDown}>
      <header>
        <button type="button" className="icon-button" title={from ? t("conversation.previousDocument", { name: nameOf(from.path) }) : t("conversation.relatedDocuments")} onClick={() => showDocument(from)} data-testid="answer-document-close"><Icon name="chevronLeft" /></button>
        <strong title={full}>{nameOf(full)}</strong>
        <button type="button" className="icon-button" title={t("conversation.findInDocumentKey", { key: MOD_KEY })} aria-pressed={finding} onClick={() => setFinding(!finding)} data-testid="answer-document-find"><Icon name="search" /></button>
        <button type="button" className="ghost" onClick={() => files.edit(folder, path)} data-testid="answer-document-edit">{t("conversation.openInEditor")}</button>
      </header>
      {finding && <DocumentFind textRef={textRef} text={text} onClose={() => setFinding(false)} />}
      {error && <p className="error" role="alert">{error}</p>}
      {/* 문서 안의 링크와 그림은 문서의 폴더에서 시작한다. */}
      <AnswerFilesContext.Provider value={{ folder: folderOf(full), document: nameOf(full), files, revision, moment: revision }}>
        <div className="answer-document-text" tabIndex={0} ref={textRef}>{text !== null && <Markdown text={text} internalLinks={false} />}</div>
      </AnswerFilesContext.Provider>
    </aside>
  );
}
