import { t } from "../../shared/i18n";
import { askConfirm } from "../design/askConfirm";
import { useRef, useState } from "react";
import type { DesktopSession } from "../session/desktopSession";
import { publicationText, type Goal, type GoalPublication, type GoalPublish } from "../session/goalControl";

function issueNumber(value: string) {
  const number = Number(value);
  return /^[1-9][0-9]*$/.test(value) && Number.isSafeInteger(number) ? number : undefined;
}

/** 목표 ID나 revision이 변경되면 상위에서 다시 마운트한다. */
export function GoalPublicationPanel({ goal, session }: { goal: Goal; session: DesktopSession }) {
  const [repository, setRepository] = useState("");
  const [epic, setEpic] = useState("");
  const [selected, setSelected] = useState(() => new Map<string, string>());
  const [preview, setPreview] = useState<GoalPublication | null>(null);
  const [published, setPublished] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const lock = useRef(false);
  const reset = () => { setPreview(null); setPublished(false); setError(""); };
  const chosen = goal.tasks.filter(task => selected.has(task.id));
  const selection: NonNullable<GoalPublish["selection"]> = {
    epicIssue: issueNumber(epic),
    tasks: chosen.map(task => ({ taskId: task.id, issueNumber: issueNumber(selected.get(task.id) ?? "") })),
  };
  const hasInvalidNumber = (epic !== "" && !selection.epicIssue)
    || [...selected.values()].some(value => value !== "" && !issueNumber(value));
  const missingPrerequisite = chosen.some(task => task.dependsOn.some(id => !selected.has(id)));
  const run = async (confirmed: boolean) => {
    if (lock.current || !repository.trim() || hasInvalidNumber || missingPrerequisite || (confirmed && (!preview?.preview || published))) return;
    if (confirmed && !await askConfirm(repository + ` ${t("work.askPublish")}`, t("work.publish"))) return;
    lock.current = true;
    setBusy(true);
    setError("");
    try {
      const response = await session.publishGoal({
        id: goal.id, revision: goal.revision, repository: repository.trim(), confirmed, selection,
      });
      setPreview(response);
      setPublished(confirmed);
    } catch (cause) {
      setPreview(null);
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
      lock.current = false;
    }
  };
  return <section className="goal-host goal-form">
    <strong>{t("work.publishOptional")}</strong>
    <fieldset className="goal-fields" disabled={busy}>
      <label>{t("work.githubRepository")}
        <input placeholder="owner/repo" value={repository} onChange={event => { setRepository(event.target.value); reset(); }} />
      </label>
      <label>{t("work.parentIssue")}
        <input inputMode="numeric" placeholder={t("work.parentIssueHint")} value={epic}
          onChange={event => { setEpic(event.target.value.trim()); reset(); }} />
      </label>
      {goal.tasks.map(task => {
        const checked = selected.has(task.id);
        return <div key={task.id} className="goal-actions">
          <label className="goal-publish-choice">
            <input type="checkbox" checked={checked} onChange={event => {
              const next = new Map(selected);
              if (event.target.checked) next.set(task.id, "");
              else next.delete(task.id);
              setSelected(next);
              reset();
            }} />
            {task.id} · {task.title}
          </label>
          {checked && <input aria-label={task.id + ` ${t("work.existingIssue")}`} inputMode="numeric"
            placeholder={t("work.existingIssueHint")} value={selected.get(task.id) ?? ""}
            onChange={event => { setSelected(new Map(selected).set(task.id, event.target.value.trim())); reset(); }} />}
        </div>;
      })}
      {hasInvalidNumber && <p role="alert">{t("work.issueNumberInvalid")}</p>}
      {missingPrerequisite && <p role="alert">{t("work.chooseDependencies")}</p>}
      <div className="goal-actions">
        <button type="button" disabled={!repository.trim() || hasInvalidNumber || missingPrerequisite}
          onClick={() => void run(false)}>{t("work.preview")}</button>
      </div>
    </fieldset>
    {error && <p role="alert">{error}</p>}
    {preview && <>
      <pre>{publicationText(preview)}</pre>
      {preview.links?.length ? <ul className="goal-links">
        {preview.links.map(link => <li key={link.number}>
          <button type="button" onClick={() => void window.akra.github.openExternal(link.url)}>
            {link.taskId ?? t("work.parent")} · #{link.number}
          </button>
        </li>)}
      </ul> : preview.urls.map(url => <button type="button" key={url} onClick={() => void window.akra.github.openExternal(url)}>{url}</button>)}
      {!published && <button type="button" disabled={busy || !preview.preview} onClick={() => void run(true)}>{t("work.confirmPublish")}</button>}
    </>}
  </section>;
}
