import { useRef, useState } from "react";
import type { TurnContextScope, TurnContextApproval, TurnContextProposal } from "../session/turnContext";

export function TurnContextReview({
  threadId, revision, attachedPaths, disabled, canSend, propose, send,
}: {
  threadId: string;
  revision: number;
  attachedPaths: readonly string[];
  disabled: boolean;
  canSend: boolean;
  propose(scope: TurnContextScope): Promise<TurnContextProposal>;
  send(approval: TurnContextApproval): void;
}) {
  const [task, setTask] = useState("");
  const [path, setPath] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [review, setReview] = useState<{ binding: string; proposal: TurnContextProposal } | null>(null);
  const scope = {
    threadId, ...(task.trim() && { taskId: task.trim() }),
    paths: [...new Set([path.trim(), ...attachedPaths].filter(Boolean))],
  };
  const binding = JSON.stringify([revision, scope]);
  const current = useRef(binding);
  const attempt = useRef(0);
  current.current = binding;
  const preview = review?.binding === binding ? review.proposal : null;

  const reviewDocuments = async () => {
    const ticket = ++attempt.current;
    setBusy(true);
    setReview(null);
    setError("");
    try {
      const proposal = await propose(scope);
      if (attempt.current === ticket && current.current === binding) setReview({ binding, proposal });
    } catch (cause) {
      if (attempt.current === ticket && current.current === binding) setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      if (attempt.current === ticket) setBusy(false);
    }
  };

  return <details className="file-attachments" onToggle={event => {
    if (!event.currentTarget.open) {
      ++attempt.current;
      setBusy(false);
      setReview(null);
    }
  }}>
    <summary>다음 턴에 관련 문서 보내기</summary>
    <fieldset disabled={disabled || busy}>
      <legend>문서 범위</legend>
      <label>작업 ID <input value={task} onChange={event => setTask(event.target.value)} /></label>
      <label>저장소 상대 경로 <input value={path} onChange={event => setPath(event.target.value)} /></label>
      <button type="button" className="subtle-button" onClick={() => void reviewDocuments()}>
        {busy ? "확인 중…" : "자료 확인"}
      </button>
    </fieldset>
    <p className="muted">관측한 문서 식별자와 버전을 보냅니다. 범위를 비워 두면 현재 저장소를 사용합니다.</p>
    {error && <p role="alert" className="error">{error}</p>}
    {preview && <div aria-live="polite" className="file-attachment-card">
      {preview.items.length ? <ul>{preview.items.map(item =>
        <li key={JSON.stringify([item.kind, item.key])}>{item.kind} · <code>{item.key}</code> · {item.observedVersion}</li>
      )}</ul> : <p>보낼 수 있는 문서가 없습니다.</p>}
      {preview.proposalId && <button type="button" className="subtle-button"
        disabled={disabled || !canSend} onClick={() => {
          if (current.current !== binding || !preview.proposalId) return;
          setReview(null);
          send({ threadId, proposalId: preview.proposalId });
        }}>자료와 함께 보내기</button>}
    </div>}
  </details>;
}
