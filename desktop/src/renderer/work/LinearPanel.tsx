import { useCallback, useEffect, useRef, useState } from "react";

import { t } from "../../shared/i18n";
import type { LinearBridge, LinearFilters, LinearIssue, LinearSummary } from "../../shared/linear";
import { providerConnectionKey, useProviderConnection } from "./useProviderConnection";
import "./LinearPanel.css";

const NO_FILTERS: LinearFilters = { teamId: null, projectId: null, currentCycle: false };
const PRIORITY = [t("work.priorityNone"), t("work.priorityUrgent"), t("work.priorityHigh"), t("work.priorityMedium"), t("work.priorityLow")];

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function IssueRow({
  issue,
  linear,
  disabled,
  onHandOff,
}: {
  issue: LinearIssue;
  linear: LinearBridge;
  disabled: boolean;
  onHandOff(issue: LinearIssue): Promise<void>;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const mounted = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  const act = async (action: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (cause) {
      if (mounted.current) setError(message(cause));
    } finally {
      if (mounted.current) setBusy(false);
    }
  };

  return (
    <li className="work-item" data-testid="linear-issue">
      <button
        type="button"
        className="work-link"
        title={issue.url}
        disabled={disabled || busy}
        onClick={() => void act(() => linear.openExternal(issue.url))}
      >
        <span className="linear-identifier">{issue.identifier}</span> {issue.title}
      </button>
      <div className="work-meta">
        <span className="muted">{PRIORITY[issue.priority] ?? t("work.priority", { priority: issue.priority })}</span>
        {issue.project && <span className="muted">{issue.project.name}</span>}
        <button
          type="button"
          disabled={disabled || busy}
          onClick={() => void act(() => onHandOff(issue))}
          aria-label={t("work.issueToThread", { id: issue.identifier })}
          data-testid="linear-hand-off"
        >
          {busy ? t("common.loading") : t("work.toThread")}
        </button>
      </div>
      {error && <div className="error" role="alert" data-testid="linear-error">{error}</div>}
    </li>
  );
}

/** 마지막에 고른 필터이다. 다른 연결에는 쓰지 않는다. 패널을 닫거나 다른 탭에 갔다 와도 남고, 앱을 끄면 잊는다. */
let lastFilters: { readonly scope: string; readonly filters: LinearFilters } | null = null;

export function LinearPanel({ linear, onHandOff }: { linear: LinearBridge; onHandOff(issue: LinearIssue): Promise<void> }) {
  const connection = useProviderConnection(linear);
  const { state, busy, run } = connection;
  const active = state?.activeConnection;
  const scope = providerConnectionKey(state);
  const [filters, setFilters] = useState<LinearFilters>(NO_FILTERS);
  const [summary, setSummary] = useState<LinearSummary | null>(null);
  const [loading, setLoading] = useState(false);
  const [listError, setListError] = useState<string | null>(null);
  const mounted = useRef(false);
  const request = useRef(0);

  const load = useCallback(async (nextFilters: LinearFilters, refresh: boolean) => {
    const id = ++request.current;
    setLoading(true);
    setListError(null);
    try {
      let next = await linear.summary(nextFilters, refresh);
      if (!mounted.current || request.current !== id) return;
      // 고른 팀이나 프로젝트의 이슈가 더 없으면 고를 칸에도 없다. 화면은 "모두" 이고 목록은 비므로 그 필터를 푼다.
      const here = (choices: readonly { readonly id: string }[], chosen: string | null) => choices.some((choice) => choice.id === chosen) ? chosen : null;
      const possible = { ...nextFilters, teamId: here(next.teams, nextFilters.teamId), projectId: here(next.projects, nextFilters.projectId) };
      if (possible.teamId !== nextFilters.teamId || possible.projectId !== nextFilters.projectId) {
        setFilters(possible);
        if (lastFilters) lastFilters = { ...lastFilters, filters: possible };
        next = await linear.summary(possible, false);
        if (!mounted.current || request.current !== id) return;
      }
      setSummary(next);
    } catch (cause) {
      if (mounted.current && request.current === id) {
        setSummary(null);
        setListError(message(cause));
      }
    } finally {
      if (mounted.current && request.current === id) setLoading(false);
    }
  }, [linear]);

  useEffect(() => {
    mounted.current = true;
    request.current++;
    const kept = lastFilters !== null && lastFilters.scope === scope ? lastFilters.filters : NO_FILTERS;
    setSummary(null); setFilters(kept); setListError(null);
    setLoading(Boolean(scope));
    if (scope) void load(kept, true);
    return () => { mounted.current = false; request.current++; };
  }, [linear, load, scope]);

  const filter = (next: LinearFilters) => {
    if (scope) lastFilters = { scope, filters: next };
    setFilters(next);
    void load(next, false);
  };
  const groups = new Map<string, { name: string; issues: LinearIssue[] }>();
  for (const issue of summary?.issues ?? []) {
    const group = groups.get(issue.state.id) ?? { name: issue.state.name, issues: [] };
    group.issues.push(issue);
    groups.set(issue.state.id, group);
  }
  const error = connection.error ?? listError;

  return (
    <aside className="work-panel linear-panel" data-testid="linear-panel" aria-label="Linear">
      <div className="work-header">
        <strong>Linear</strong>
        {active && <span className="muted linear-viewer">{active.metadata.accountName}</span>}
        {active && <span className="work-actions">
          <button type="button" onClick={() => void load(filters, true)} disabled={busy || loading} data-testid="linear-refresh">{t("common.refresh")}</button>
          <button type="button" onClick={() => void run(() => linear.connect())} disabled={busy || !connection.canConnect} data-testid="linear-reconnect">{t("work.changeConnection")}</button>
          <button type="button" onClick={() => void run(() => linear.disconnect())} data-testid="linear-disconnect">{t("work.disconnect")}</button>
        </span>}
      </div>
      {!state && !error && <p className="muted work-section" role="status">{t("work.checkingConnection")}</p>}
      {state && !active && <div className="work-section work-form" data-testid="linear-connect">
        <p className="muted">{t("work.linearHint")}</p>
        <p className="muted">{t("work.linearKeyHint")}</p>
        <button type="button" disabled={busy || !connection.canConnect} onClick={() => void run(() => linear.connect())} data-testid="linear-connect-submit">
          {busy ? t("common.checking") : t("work.connectInWindow")}
        </button>
        {!connection.canConnect && <p className="muted" role="status">{t("work.noCredentialInput")}</p>}
      </div>}
      {connection.canMigrate && <div className="work-section">
        <button type="button" disabled={busy} onClick={() => void run(() => linear.migrateLegacy())} data-testid="linear-migrate">
          {connection.legacy.kind === "pending" ? t("work.checkMigration") : t("work.migrate")}
        </button>
        <p className="muted">{t("work.migrateKeyHint")}</p>
      </div>}
      {connection.canCleanLegacy && <div className="work-section" role="status">
        <p className="muted">{t("work.legacyLeft")}</p>
        <button type="button" disabled={busy} onClick={() => void run(() => linear.disconnect())} data-testid="linear-disconnect-legacy">{t("work.deleteLegacy")}</button>
      </div>}
      {(busy || connection.pending) && <div className="work-section" role="status">
        {t("work.checkingOperation")}
        <button type="button" onClick={() => void run(() => linear.cancel())} data-testid="linear-cancel">{t("work.cancelOperation")}</button>
      </div>}
      {state?.operation?.cleanupPending && <p className="muted work-section" role="status">{state.operation.kind === "disconnect" ? t("work.cleanupAfterDisconnect") : t("work.cleanupOld")}</p>}
      {error && <div className="error work-section" role="alert" data-testid="linear-error">{error}</div>}
      {(error || connection.pending || state?.operation?.cleanupPending) && <div className="work-section">
        <button type="button" onClick={() => void run(() => linear.retry())} data-testid="linear-retry">{state?.operation?.kind === "disconnect" && state.operation.cleanupPending ? t("work.retryDelete") : t("work.checkStateAgain")}</button>
      </div>}
      {active && (
        <div className="work-section linear-filters" aria-label={t("work.issueFilter")}>
          <label>
            {t("work.team")}
            <select
              value={filters.teamId ?? ""}
              disabled={busy}
              onChange={(event) => filter({ ...filters, teamId: event.target.value || null })}
              data-testid="linear-team"
            >
              <option value="">{t("work.allTeams")}</option>
              {summary?.teams.map((team) => <option key={team.id} value={team.id}>{team.name}</option>)}
            </select>
          </label>
          <label>
            {t("common.project")}
            <select
              value={filters.projectId ?? ""}
              disabled={busy}
              onChange={(event) => filter({ ...filters, projectId: event.target.value || null })}
              data-testid="linear-project"
            >
              <option value="">{t("work.allProjects")}</option>
              {summary?.projects.map((project) => <option key={project.id} value={project.id}>{project.name}</option>)}
            </select>
          </label>
          <label className="linear-cycle">
            <input
              type="checkbox"
              checked={filters.currentCycle}
              disabled={busy}
              onChange={(event) => filter({ ...filters, currentCycle: event.target.checked })}
              data-testid="linear-cycle"
            />
            {t("work.currentCycle")}
          </label>
        </div>
      )}
      {loading && <p className="muted work-section" role="status" data-testid="linear-loading">{t("common.loading")}</p>}
      {active && !loading && summary && (
        <div className="work-scroll">
          <div className="work-section">
            <h3>{t("work.myIssues", { count: summary.issues.length })}</h3>
            <p className="muted">{t("work.issuesLimit", { limit: summary.limit })}</p>
            {summary.issues.length === 0 && (
              <p className="muted" role="status" data-testid={summary.totalCached === 0 ? "linear-empty" : "linear-filtered-empty"}>
                {summary.totalCached === 0 ? t("work.noIssues") : t("work.noFilterMatch")}
              </p>
            )}
          </div>
          {[...groups].map(([id, group]) => (
            <section key={id} className="work-section" aria-label={group.name}>
              <h3>{group.name} ({group.issues.length})</h3>
              <ul>
                {group.issues.map((issue) => (
                  <IssueRow key={issue.id} issue={issue} linear={linear} disabled={busy} onHandOff={onHandOff} />
                ))}
              </ul>
            </section>
          ))}
        </div>
      )}
    </aside>
  );
}
