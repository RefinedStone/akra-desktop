// 작업 파일의 줄 범위를 골라 초안에 붙이는 칸이다. 입력창의 "+" 안에 있다 (plan 47).
import { useState } from "react";
import { t } from "../../shared/i18n";
import { setFileList, useUiStore } from "../session/uiStore";
import { COPIED_SELECTION, readSource, type ManifestRequest } from "./attachmentSource";
import { captureSelection, lineSpan, targetKey, type DraftTarget, type FileAttachment } from "./fileAttachment";

export function FileRangeForm({ target, turnId, request, disabled, done }: {
  target: DraftTarget; turnId: string | null; request: ManifestRequest; disabled: boolean; done(): void;
}) {
  const [path, setPath] = useState(""), [start, setStart] = useState("1"), [end, setEnd] = useState("1");
  const [error, setError] = useState(""), [busy, setBusy] = useState(false);
  const key = targetKey(target);
  const all = useUiStore((s) => s.fileLists);
  const others = Object.entries(all).filter(([k]) => k !== key).flatMap(([k, list]) => list.map(item => ({ k, item })));
  const add = (item: FileAttachment) => setFileList(key, [...(useUiStore.getState().fileLists[key] ?? []), item]);
  const attach = async () => {
    setBusy(true); setError("");
    try {
      const { diff, manifestLedger } = await readSource(request, target, { path });
      add(await captureSelection(diff, { startLine: Number(start), endLine: Number(end) },
        { target, turnId, manifestId: manifestLedger.id, manifestLedger, draftRevision: Date.now() }));
      done();
    } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(false); }
  };
  const copy = (item: FileAttachment) => {
    try { add({ ...item, attachmentId: crypto.randomUUID(), draftRevision: Date.now(), included: true,
      staleReason: COPIED_SELECTION, useOriginal: false }); done(); }
    catch (e) { setError(e instanceof Error ? e.message : String(e)); }
  };
  return <form className="pop-form" aria-label={t("conversation.attachRange")} onSubmit={event => { event.preventDefault(); void attach(); }}>
    <h4>{t("conversation.fileAndLines")}</h4>
    <fieldset disabled={disabled || busy}><legend>{t("conversation.rangeLegend")}</legend>
      <label>{t("conversation.relativePath")}<input autoFocus value={path} onChange={e => setPath(e.target.value)} /></label>
      <div className="pop-form-pair">
        <label>{t("conversation.firstLine")}<input type="number" min="1" value={start} onChange={e => setStart(e.target.value)} /></label>
        <label>{t("conversation.lastLine")}<input type="number" min="1" value={end} onChange={e => setEnd(e.target.value)} /></label>
      </div>
      <button type="submit" className="button primary" disabled={!path}>{t("conversation.attachSelection")}</button>
    </fieldset>
    {error && <p className="error" role="alert">{error}</p>}
    <p className="muted">{t("conversation.attachLimits")}</p>
    {others.length > 0 && <details><summary>{t("conversation.fromOtherDraft")}</summary>
      {others.map(({ k, item }) => <button key={k + item.attachmentId} type="button" className="pop-row" disabled={disabled} onClick={() => copy(item)}>
        {item.filePath}:{lineSpan(item.startLine, item.endLine)}<small className="muted">{item.origin.worktree}</small>
      </button>)}
    </details>}
  </form>;
}
