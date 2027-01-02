import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { locale, t } from "../../shared/i18n";
import type { ReadResult, WorkView } from "../../shared/akraWork";
import type { AkraSurfaceSource } from "./akraSurface";
import { visibleWork, shortLabel } from "./focusModel";
import { owner } from "./manyProjects";
import { preparationWorkspaces } from "./watchPreparation";
import "./watch.css";

import type { WatchCard, WatchRequest } from "../../shared/akraWatch";

export function useWatches(source: AkraSurfaceSource, snapshot: ReadResult, workspace: string | null) {
  const scope = useMemo(() => ({ source, snapshot, workspace }), [source, snapshot, workspace]);
  const [rows, setRows] = useState<{scope: typeof scope; cards: WatchCard[]}>();
  const [selection, setSelection] = useState<{source: AkraSurfaceSource; id: string; project: string; generation: number}>();
  const [failed, setFailed] = useState<typeof scope>();
  const [reading, setReading] = useState<typeof scope>();
  const [busy, pending] = useState(false);
  const serial = useRef(0);
  const current = useRef<typeof scope | undefined>(undefined);
  const latestRun = useRef<((request: WatchRequest) => Promise<void>) | undefined>(undefined);
  const writing = useRef(false);
  const needsRefresh = useRef(false);
  const dismissal = useRef<{selection: NonNullable<typeof selection>; action: "revoke" | "later"; version: number} | undefined>(undefined);
  const many = !!snapshot.projects;
  const available = snapshot.works.filter(v => many && !!v.work.projectId && visibleWork(v, owner(snapshot.projects!, v.work)));
  // Work revisions and lock generations are authority for the displayed record. No stale row may
  // masquerade as absence (registration) or as a current permission while a new snapshot loads.
  const loaded = rows?.scope === scope && failed !== scope;
  const cards = loaded ? rows.cards.filter(c => available.some(v => v.work.id === c.workId)) : [];
  const chosen = selection?.source === source ? available.find(v => v.work.id === selection.id &&
    v.work.projectId?.id === selection.project && v.work.projectId.generation === selection.generation) : undefined;
  const select = (id?: string) => {
    const v = available.find(v => v.work.id === id);
    setSelection(v?.work.projectId ? {source, id: v.work.id, project: v.work.projectId.id, generation: v.work.projectId.generation} : undefined);
  };
  const card = cards.find(c => c.workId === chosen?.work.id);
  // A previously confirmed absence only keeps local inputs mounted. It is never current
  // authority to register: run() still requires an authoritative fresh list and work version.
  const previous = rows?.scope.snapshot;
  const registrationDraft = !!(chosen?.work.stage === "done" && rows?.scope.source === source &&
    previous?.projects && previous.lockChanges === snapshot.lockChanges &&
    !rows.cards.some(c => c.workId === chosen.work.id) &&
    previous.works.some(v => v.work.id === chosen.work.id && v.work.version === chosen.work.version &&
      v.work.stage === "done" && v.work.projectId?.id === chosen.work.projectId?.id &&
      v.work.projectId?.generation === chosen.work.projectId?.generation &&
      visibleWork(v, owner(previous.projects!, v.work))));
  const decisions = cards.filter(c => c.kind !== "ci" && (c.status === "changed" || c.status === "reconfirm"));
  const alerts = cards.filter(c => c.kind === "ci" && c.status === "changed");
  const run = async (request: WatchRequest) => {
    if (!source.watch || current.current !== scope || !many) return;
    const write = request.action !== "list";
    if (writing.current) { if (!write) needsRefresh.current = true; return; }
    if (write) {
      const view = available.find(v => v.work.id === request.workId);
      const record = cards.find(c => c.workId === request.workId);
      if (!loaded || reading === scope || !view || view !== chosen || request.workVersion !== view.work.version ||
        request.version !== (record?.version ?? 0) ||
        (request.action === "register" ? !!record || view.work.stage !== "done" : !record) ||
        (record?.kind === "ci" && ["once", "grant", "reconfirm"].includes(request.action))) return;
      writing.current = true; pending(true);
    } else setReading(scope);
    const ticket = ++serial.current;
    try {
      const next = await source.watch(request);
      if (selection && (request.action === "revoke" || request.action === "later"))
        dismissal.current = {selection, action: request.action, version: request.version};
      if (serial.current === ticket && current.current === scope) {
        setRows({scope, cards: next});
        setFailed(undefined);
        // A write may publish work/changed before its reply. Only an authoritative list can
        // confirm dismissal, and only the selection that initiated it may be closed.
        const done = dismissal.current;
        if (done) {
          const record = next.find(row => row.workId === done.selection.id);
          if (done.action === "revoke" ? !record : record?.status === "paused" && record.version > done.version)
            setSelection(value => value === done.selection ? undefined : value);
          dismissal.current = undefined;
        }
      }
    } catch {
      if (serial.current === ticket && current.current === scope) {
        setFailed(scope);
        // Keep prior absence only for the local draft; failed scope invalidates all displayed cards and writes.
      }
    } finally {
      if (write) {
        writing.current = false;
        pending(false);
        if (needsRefresh.current || current.current !== scope) {
          needsRefresh.current = false;
          // The initiating closure can no longer name the current lock/project scope.
          void latestRun.current?.({action:"list"});
        }
      } else if (serial.current === ticket && current.current === scope) setReading(undefined);
    }
  };
  useLayoutEffect(() => {
    current.current = scope;
    latestRun.current = run;
    if (selection && !chosen) setSelection(undefined);
    return () => { current.current = undefined; latestRun.current = undefined; };
  });
  useEffect(() => {
    if (!source.watch || !many) return;
    const refresh = () => {
      for (const folder of preparationWorkspaces(snapshot, workspace)) {
        void source.prepare?.(folder).catch(() => undefined);
      }
      void run({ action: "list" });
    };
    refresh();
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, [scope]);
  const choices = available.filter(v => v === chosen || [...decisions, ...alerts].some(c => c.workId === v.work.id));
  return { run, select, chosen, card, choices, decisions, alerts, cards, loaded, registrationDraft, problem: failed === scope,
    busy: busy || reading === scope, supported: !!source.watch && many };
}
const statusLabels = {
  external: "akra.guard.external",
  reconfirm: "akra.guard.reconfirm",
  healthy: "akra.guard.healthy",
  unknown: "akra.guard.unknown",
  changed: "akra.guard.jsonChanged",
  paused: "akra.guard.paused",
  approved: "akra.guard.approved",
  sent: "akra.guard.sent",
  review: "akra.guard.review",
  merged: "akra.guard.jsonMerged",
  restored: "akra.guard.restored",
  failed: "akra.guard.failed",
  replaced: "akra.guard.replaced",
  stopped: "akra.guard.stopped",
} as const satisfies Record<WatchCard["status"], string>;

const ciStatusLabels = {
  healthy: "akra.guard.ciPassed",
  changed: "akra.guard.ciFailed",
  paused: "akra.guard.ciDeferred",
  unknown: "akra.guard.ciUnknown",
} as const;
function labelFor(card: WatchCard) {
  if (card.kind === "ci" && card.status in ciStatusLabels)
    return ciStatusLabels[card.status as keyof typeof ciStatusLabels];
  return statusLabels[card.status];
}

function displayValue(value: WatchCard["observed"]): string {
  if (value === true) return t("akra.guard.on");
  if (value === false) return t("akra.guard.off");
  return value == null ? "—" : String(value);
}

export function WatchSheet({ view, state, back }: { view: WorkView; state: ReturnType<typeof useWatches>; back(): void }) {
  const { work } = view;
  const { card, choices, loaded, registrationDraft, problem, busy, run, select } = state;
  const [path, setPath] = useState("");
  const [pointer, setPointer] = useState("");
  const [kind, setKind] = useState<"json" | "ci">("json");
  const [workflow, setWorkflow] = useState("");
  const workflowHint = useId();
  const workflowId = Number(workflow);
  const workflowDigits = /^[1-9][0-9]*$/.test(workflow);
  const validWorkflow = workflowDigits && Number.isSafeInteger(workflowId);
  const invalidWorkflow = workflow !== "" && !validWorkflow;
  const isCi = card?.kind === "ci";
  const ci = isCi ? card.ci : undefined;
  const first = useRef<HTMLButtonElement>(null);
  const close = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => { (first.current && !first.current.disabled ? first.current : close.current)?.focus(); }, [work.id]);
  const act = (action: Exclude<WatchRequest["action"],"list">) => void run({ action, workId: work.id, version: card?.version ?? 0, workVersion: work.version,
    ...(action === "register" ? kind === "ci" ? {workflowId} : {path, pointer} : {}) });
  const decide = card?.status === "changed" || card?.status === "paused";
  return <section className="akra-projects akra-guard" id="akra-project-progress" data-testid="akra-guard" data-detail-open="true">
    <div className="akra-line"><b className="akra-grow">{shortLabel(work.project,36)}</b><button className="akra-link" ref={close} onClick={back}>{t("akra.guard.close")}</button></div>
    <div className="akra-scroll" aria-live="polite">
      {choices.length > 1 && <label>{t("akra.guard.selectCheck")}<select data-testid="akra-watch-select" value={work.id} onChange={e => select(e.target.value)}>
        {choices.map(v => <option key={v.work.id} value={v.work.id}>{shortLabel(v.work.project,36)} · {shortLabel(v.work.goal,72)}</option>)}
      </select></label>}
      <h2>{card ? t(labelFor(card)) : t("akra.guard.watchCompletedWork")}</h2>
      <p>{shortLabel(work.goal,120)}</p>
      {problem || (isCi && !ci) ? <p role="alert">{t("akra.guard.failure")}</p> : !loaded ? <p>{t("akra.guard.loading")}</p> : card && ci ? <>
        <p className="akra-guard-path">{t("akra.guard.ciWorkflow")} #{ci.workflowId} · {card.path}</p>
        <p>{t("akra.guard.ciNotifyOnly")}</p>
        <dl>
          <dt>{t("akra.guard.ciBaseline")}</dt><dd><strong>{t("akra.guard.ciRun",{id:ci.baselineRun, attempt:ci.baselineAttempt})}</strong> · <span title={card.baseline}>{card.baseline.slice(0,9)}</span></dd>
          <dt>{t("akra.guard.current")}</dt><dd>{ci.currentRun && ci.currentAttempt ? t("akra.guard.ciRun",{id:ci.currentRun, attempt:ci.currentAttempt}) : "?"} · <span title={card.commit ?? undefined}>{card.commit?.slice(0,9) ?? "?"}</span>{card.checkedAt > 0 && <> · {new Date(card.checkedAt).toLocaleString(locale())}</>}</dd>
        </dl>
        <p>{t("akra.guard.ciRemaining",{count:ci.readsLeft,until:new Date(ci.until).toLocaleString(locale())})}</p>
        <button className="akra-link" disabled={busy} onClick={() => act("revoke")}>{t("akra.guard.ciRevoke")}</button>
      </> : card ? <>
        <p className="akra-guard-path">{card.path} · {card.pointer}</p>
        <p>{t("akra.guard.jsonBaselineSource")} {t("akra.guard.jsonBaselineNote")}</p>
        <dl><dt>{t("akra.guard.jsonBaseline")}</dt><dd><strong>{displayValue(card.expected)}</strong> · {card.baseline.slice(0,9)}</dd>
          <dt>{t("akra.guard.current")}</dt><dd><strong>{displayValue(card.observed)}</strong> · {card.commit?.slice(0,9) ?? "?"} · {card.checkedAt > 0 ? new Date(card.checkedAt).toLocaleString(locale()) : "?"}</dd></dl>
        {decide && <p>{t("akra.guard.scope")}</p>}
        {card.repairsLeft > 0 && <p>{t("akra.guard.remaining",{ count: card.repairsLeft, until: new Date(card.deadline).toLocaleString(locale()) })}</p>}
        {["merged","restored","failed"].includes(card.status) && <p>{t("akra.guard.unverified")}</p>}
        {!card.ready && <p className="akra-dim">{t("akra.guard.noBudget")}</p>}
        {(card.status === "healthy" || card.status === "restored") && !card.repairsLeft && card.ready && <details>
          <summary>{t("akra.guard.manage")}</summary>
          <p>{t("akra.guard.limit")}</p>
          <button disabled={busy} onClick={() => act("grant")}>{t("akra.guard.grant")}</button>
        </details>}
        <button className="akra-link" disabled={busy} onClick={() => act("revoke")}>{t("akra.guard.revoke")}</button>
      </> : null}
      {registrationDraft && <>
        <label>{t("akra.guard.checkKind")}<select value={kind} onChange={e => setKind(e.target.value === "ci" ? "ci" : "json")}>
          <option value="json">{t("akra.guard.jsonKind")}</option>
          <option value="ci">{t("akra.guard.ciKind")}</option>
        </select></label>
        {kind === "ci" ? <>
          <p id={workflowHint}>{t("akra.guard.ciRegister")}</p>
          <label>{t("akra.guard.ciWorkflow")}<input inputMode="numeric"
            aria-invalid={invalidWorkflow} aria-describedby={invalidWorkflow ? workflowHint + "-error" : workflowHint}
            value={workflow} placeholder="123456" onChange={e => setWorkflow(e.target.value)}/></label>
          {invalidWorkflow && <p id={workflowHint + "-error"} role="alert" data-tone="warn">{t(workflowDigits ? "akra.guard.ciTooLarge" : "akra.guard.ciInvalid")}</p>}
        </> : <>
          <p>{t("akra.guard.jsonRegister")} {t("akra.guard.jsonBaselineNote")}</p>
          <label>{t("akra.guard.path")}<input value={path} placeholder="preferences.json" onChange={e => setPath(e.target.value)}/></label>
          <label>{t("akra.guard.pointer")}<input value={pointer} placeholder="/rememberModel" onChange={e => setPointer(e.target.value)}/></label>
        </>}
      </>}
    </div>
    <div className="akra-options">
      {!isCi && card?.status === "reconfirm" && <button type="button" ref={first} className="primary" disabled={busy || !card.ready}
        onClick={() => act("reconfirm")}>{t("akra.guard.resume")}</button>}
      {!isCi && decide && card && <>
        <button type="button" ref={first} className="primary" disabled={busy || !card.ready} onClick={() => act("once")}>{t("akra.guard.once")}</button>
        <button type="button" disabled={busy} onClick={() => act("later")}>{t("akra.guard.later")}</button>
      </>}
      {ci && card?.status === "changed" && <button type="button" ref={first} disabled={busy} onClick={() => act("later")}>{t("akra.guard.ciLater")}</button>}
      {ci && card?.status !== "stopped" && card?.status !== "replaced" && <button type="button" disabled={busy || ci.readsLeft <= 0 || ci.until <= Date.now()} onClick={() => act("recheck")}>{t("akra.guard.ciRecheck")}</button>}
      {registrationDraft && <button className="primary" disabled={!loaded || problem || busy || (kind === "ci" ? !validWorkflow : !path || !pointer)} onClick={() => act("register")}>{t("akra.guard.start")}</button>}
      <button disabled={busy} onClick={() => void run({ action: "list" })}>{t("akra.guard.refresh")}</button>
    </div>
  </section>;
}
