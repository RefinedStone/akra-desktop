import { useRef, useState } from "react";
import { t } from "../../shared/i18n";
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

  return <section className="pop-form" aria-label={t("conversation.sendDocuments")}>
    <h4>{t("conversation.sendDocuments")}</h4>
    <fieldset disabled={disabled || busy}>
      <legend>{t("conversation.documentScope")}</legend>
      <label>{t("conversation.taskId")} <input value={task} onChange={event => setTask(event.target.value)} /></label>
      <label>{t("conversation.relativePath")} <input value={path} onChange={event => setPath(event.target.value)} /></label>
      <button type="button" className="subtle-button" onClick={() => void reviewDocuments()}>
        {busy ? t("common.checking") : t("conversation.checkMaterial")}
      </button>
    </fieldset>
    <p className="muted">{t("conversation.materialHint")}</p>
    {error && <p role="alert" className="error">{error}</p>}
    {preview && <div aria-live="polite" className="file-attachment-card">
      {preview.items.length ? <ul>{preview.items.map(item =>
        <li key={JSON.stringify([item.kind, item.key])}>{item.kind} · <code>{item.key}</code> · {item.observedVersion}</li>
      )}</ul> : <p>{t("conversation.noDocuments")}</p>}
      {preview.proposalId && <button type="button" className="subtle-button"
        disabled={disabled || !canSend} onClick={() => {
          if (current.current !== binding || !preview.proposalId) return;
          setReview(null);
          send({ threadId, proposalId: preview.proposalId });
        }}>{t("conversation.sendWithMaterial")}</button>}
    </div>}
  </section>;
}
