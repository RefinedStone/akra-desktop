// Jira reads and credential ownership live in the Gateway. This view never receives a token.
import { type FormEvent, useState } from "react";
import type { JiraBridge, JiraDeployment, JiraIssue } from "../../shared/bridge";
import { t } from "../../shared/i18n";
import type { ConnectionConfiguration } from "../../shared/providerCredentials";
import { useAction } from "./useAction";
import { useLastRead } from "./useLastRead";
import { providerConnectionKey, useProviderConnection } from "./useProviderConnection";

const CATEGORY_CLASS: Record<string, string> = { new: "checks-expected", indeterminate: "checks-pending", done: "checks-success" };

function ConnectForm({ initial, busy, supported, connect }: {
  initial?: ConnectionConfiguration; busy: boolean; supported: boolean; connect(configuration: ConnectionConfiguration): void;
}) {
  const [deployment, setDeployment] = useState<JiraDeployment>(initial?.deployment ?? "cloud");
  const [siteUrl, setSiteUrl] = useState(initial?.siteUrl ?? "");
  const [email, setEmail] = useState(initial?.email ?? "");
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!busy && supported) connect({ siteUrl: siteUrl.trim(), deployment, ...(deployment === "cloud" ? { email: email.trim() } : {}) });
  };
  return (
    <form className="work-section work-form" onSubmit={submit} data-testid="jira-connect">
      <p className="muted">{t("work.jiraHint")}</p>
      <label>{t("work.kind")}
        <select value={deployment} onChange={event => setDeployment(event.target.value as JiraDeployment)} disabled={busy}>
          <option value="cloud">{t("work.jiraCloud")}</option>
          <option value="server">Server / Data Center (PAT)</option>
        </select>
      </label>
      <label>{t("work.address")}
        <input value={siteUrl} onChange={event => setSiteUrl(event.target.value)} placeholder={t("work.jiraExample")} required disabled={busy} data-testid="jira-site" />
      </label>
      {deployment === "cloud" && <label>{t("work.email")}
        <input type="email" value={email} onChange={event => setEmail(event.target.value)} autoComplete="username" required disabled={busy} data-testid="jira-email" />
      </label>}
      <button type="submit" disabled={busy || !supported} data-testid="jira-connect-submit">{busy ? t("common.checking") : t("work.connectInWindow")}</button>
      {!supported && <p className="muted" role="status">{t("work.noCredentialInput")}</p>}
    </form>
  );
}

function IssueRow({ issue, jira, onEdit, onHandOff }: { issue: JiraIssue; jira: JiraBridge; onEdit?: (issue:JiraIssue) => Promise<void>; onHandOff(issue: JiraIssue): Promise<void> }) {
  const { busy, error, run } = useAction();
  return (
    <li className="work-item" data-testid="jira-issue">
      <button type="button" className="work-link" onClick={() => void run(() => jira.openExternal(issue.url))} title={issue.url}>{issue.key} {issue.summary}</button>
      <div className="work-meta">
        {issue.status && <span className={"work-badge " + (CATEGORY_CLASS[issue.statusCategory ?? ""] ?? "")}>{issue.status}</span>}
        {issue.issueType && <span className="muted">{issue.issueType}</span>}
        {issue.priority && <span className="muted">· {issue.priority}</span>}
        <button type="button" onClick={() => void run(() => onHandOff(issue))} disabled={busy} data-testid="jira-hand-off">{busy ? t("common.loading") : t("work.toThread")}</button>
        {onEdit && <button type="button" disabled={busy} onClick={() => void run(() => onEdit(issue))}>{t("work.edit")}</button>}
      </div>
      {error && <div className="error">{error}</div>}
    </li>
  );
}

export function JiraPanel({ jira, onEdit, onHandOff }: { jira: JiraBridge; onEdit?: (issue:JiraIssue) => Promise<void>; onHandOff(issue: JiraIssue): Promise<void> }) {
  const connection = useProviderConnection(jira);
  const { state, busy, error, run } = connection;
  const active = state?.activeConnection;
  const scope = providerConnectionKey(state);
  const [editing, setEditing] = useState(false);
  const { value: summary, failure, reading, refresh, scroll } = useLastRead(scope ? `jira ${scope}` : null, () => jira.summary());

  return (
    <aside className="work-panel" data-testid="jira-panel" aria-label="Jira">
      <div className="work-header">
        <strong>Jira</strong>
        {active && <span className="muted">{active.metadata.configuration.email ?? active.metadata.accountName}</span>}
        {active && <span className="work-actions">
          <button type="button" onClick={refresh} disabled={reading} data-testid="jira-refresh">{reading ? t("common.loading") : t("common.refresh")}</button>
          <button type="button" onClick={() => setEditing(value => !value)} disabled={busy || !connection.canConnect}>{t("work.changeConnection")}</button>
          <button type="button" onClick={() => void run(() => jira.disconnect())} data-testid="jira-disconnect">{t("work.disconnect")}</button>
        </span>}
      </div>
      {!state && !error && <p className="muted work-section" role="status">{t("work.checkingConnection")}</p>}
      {state && (!active || editing) && <ConnectForm key={scope || "new"} initial={active?.metadata.configuration} busy={busy} supported={connection.canConnect}
        connect={configuration => { void run(() => jira.connect(configuration)).then(done => { if (done) setEditing(false); }); }} />}
      {connection.canMigrate && <div className="work-section">
        <button type="button" disabled={busy} onClick={() => void run(() => jira.migrateLegacy())} data-testid="jira-migrate">
          {connection.legacy.kind === "pending" ? t("work.checkMigration") : t("work.migrate")}
        </button>
        <p className="muted">{t("work.migrateTokenHint")}</p>
      </div>}
      {connection.canCleanLegacy && <div className="work-section" role="status">
        <p className="muted">{t("work.legacyLeft")}</p>
        <button type="button" disabled={busy} onClick={() => void run(() => jira.disconnect())} data-testid="jira-disconnect-legacy">{t("work.deleteLegacy")}</button>
      </div>}
      {(busy || connection.pending) && <div className="work-section" role="status">
        {t("work.checkingOperation")}
        <button type="button" onClick={() => void run(() => jira.cancel())} data-testid="jira-cancel">{t("work.cancelOperation")}</button>
      </div>}
      {state?.operation?.cleanupPending && <p className="muted work-section" role="status">{state.operation.kind === "disconnect" ? t("work.cleanupAfterDisconnect") : t("work.cleanupOld")}</p>}
      {error && <div className="error work-section" role="alert" data-testid="jira-error">{error}</div>}
      {(error || connection.pending || state?.operation?.cleanupPending) && <div className="work-section">
        <button type="button" onClick={() => void run(() => jira.retry())} data-testid="jira-retry">{state?.operation?.kind === "disconnect" && state.operation.cleanupPending ? t("work.retryDelete") : t("work.checkStateAgain")}</button>
      </div>}
      {active && failure !== null && <div className="error work-section" data-testid="jira-error">{summary && `${t("work.lastReadBelow")} `}{failure}</div>}
      {active && summary && <div className="work-scroll" {...scroll}><section className="work-section">
        <h3>{t("work.myTickets", { count: summary.issues.length })}</h3>
        {summary.issues.length === 0 && <p className="muted">{t("work.noTickets")}</p>}
        <ul>{summary.issues.map(issue => <IssueRow key={issue.key} issue={issue} jira={jira} onEdit={onEdit} onHandOff={onHandOff} />)}</ul>
      </section></div>}
    </aside>
  );
}
