import { useRef, useState } from "react";
import type { DesktopSession } from "../session/desktopSession";
import type { GoalKey, GoalPublication } from "../session/goalControl";

/** 목표 ID나 revision이 변경되면 상위에서 다시 마운트한다. */
export function GoalPublicationPanel({ goal, session }: { goal: GoalKey; session: DesktopSession }) {
  const [repository, setRepository] = useState("");
  const [preview, setPreview] = useState<GoalPublication | null>(null);
  const [published, setPublished] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const lock = useRef(false);
  const run = async (confirmed: boolean) => {
    if (lock.current || !repository.trim() || (confirmed && (!preview?.preview || published))) return;
    if (confirmed && !window.confirm(repository + " 저장소에 미리 본 이슈를 발행할까요? 외부에 공개될 수 있습니다.")) return;
    lock.current = true;
    setBusy(true);
    setError("");
    try {
      const response = await session.publishGoal({ id: goal.id, revision: goal.revision, repository: repository.trim(), confirmed });
      setPreview(response);
      setPublished(confirmed);
    } catch (cause) {
      setPreview(null);
      setError(String(cause));
    } finally {
      setBusy(false);
      lock.current = false;
    }
  };
  return <details>
    <summary>GitHub 이슈 발행 · 선택 사항</summary>
    <div className="goal-actions">
      <input aria-label="GitHub 저장소" placeholder="owner/repo" value={repository} disabled={busy}
        onChange={event => { setRepository(event.target.value); setPreview(null); setPublished(false); setError(""); }} />
      <button type="button" disabled={busy || !repository.trim()} onClick={() => void run(false)}>미리 보기</button>
    </div>
    {error && <p role="alert">{error}</p>}
    {preview && <>
      <pre>{preview.preview}</pre>
      {preview.urls.map(url => <button type="button" key={url} onClick={() => void window.akra.github.openExternal(url)}>{url}</button>)}
      {!published && <button type="button" disabled={busy || !preview.preview} onClick={() => void run(true)}>이슈 발행 확인</button>}
    </>}
  </details>;
}
