import { useEffect, useRef, useState } from "react";
import { t } from "../../shared/i18n";
import type { ReadResult, WorkView } from "../../shared/akraWork";
import type { AkraSurfaceSource } from "./akraSurface";
import { visibleWork, shortLabel } from "./focusModel";
import { owner } from "./manyProjects";
import "./watch.css";

import type { WatchCard, WatchRequest } from "../../shared/akraWatch";

export function useWatches(source: AkraSurfaceSource, snapshot: ReadResult, workspace: string | null) {
  const [rows, setRows] = useState<{source: AkraSurfaceSource; locks?: number; cards: WatchCard[]}>();
  const [selected, select] = useState<string>();
  const [problem, error] = useState(false);
  const [busy, pending] = useState(false);
  const serial = useRef(0);
  const locks = snapshot.lockChanges;
  const many = !!snapshot.projects;
  const requested = useRef(false);
  const needsRefresh = useRef(false);
  const run = async (request: WatchRequest) => {
    if (!source.watch) return;
    if (requested.current) { needsRefresh.current = true; return; }
    const ticket = ++serial.current;
    const write = request.action !== "list";
    if (write) { requested.current = true; pending(true); }
    try {
      const cards = await source.watch(request);
      if (serial.current === ticket) {
        setRows({ source, locks, cards });
        error(false);
        if (request.action === "revoke" || request.action === "later") select(undefined);
      }
    } catch { if (serial.current === ticket) { error(true); setRows(undefined); } }
    finally {
      if (write) {
        requested.current = false;
        pending(false);
        if (needsRefresh.current) { needsRefresh.current = false; void run({action:"list"}); }
      }
    }
  };
  useEffect(() => {
    if (!source.watch || !many) return;
    const refresh = () => {
      const recent = snapshot.works.filter(v => v.work.projectId && v.work.stage !== "stopped" && visibleWork(v, owner(snapshot.projects!, v.work)))
        .map(v => v.work.repository?.workspace).filter((p): p is string => !!p);
      for (const folder of new Set([workspace, ...recent.slice(-3)])) {
        if (folder) void source.prepare?.(folder).catch(() => undefined);
      }
      void run({ action: "list" });
    };
    refresh();
    window.addEventListener("focus", refresh);
    return () => { if (!requested.current) serial.current++; window.removeEventListener("focus", refresh); };
  }, [source, workspace, many, locks, snapshot.works]);
  const cards = rows?.source === source && rows.locks === locks && many ? rows.cards : [];
  const shown = (v: WorkView) => many && !!v.work.projectId && visibleWork(v, owner(snapshot.projects!, v.work));
  const available = snapshot.works.filter(shown);
  const chosen = available.find(v => v.work.id === selected);
  const decisions = cards.filter(c => (c.status === "changed" || c.status === "reconfirm") && available.some(v => v.work.id === c.workId));
  const card = cards.find(c => c.workId === selected);
  return { run, selected, select, chosen, card, decisions, cards, problem, busy, supported: !!rows && !!source.watch && many };
}

const statusLabels = {
  external: "akra.guard.external",
  reconfirm: "akra.guard.reconfirm",
  healthy: "akra.guard.healthy",
  unknown: "akra.guard.unknown",
  changed: "akra.guard.changed",
  paused: "akra.guard.paused",
  approved: "akra.guard.approved",
  sent: "akra.guard.sent",
  review: "akra.guard.review",
  merged: "akra.guard.merged",
  restored: "akra.guard.restored",
  failed: "akra.guard.failed",
  replaced: "akra.guard.replaced",
  stopped: "akra.guard.stopped",
} as const satisfies Record<WatchCard["status"], string>;

function displayValue(value: WatchCard["observed"]): string {
  if (value === true) return t("akra.guard.on");
  if (value === false) return t("akra.guard.off");
  return value == null ? "—" : String(value);
}

export function WatchSheet({ view, state, back }: { view: WorkView; state: ReturnType<typeof useWatches>; back(): void }) {
  const { work } = view;
  const { card, problem, busy, run } = state;
  const [path, setPath] = useState("");
  const [pointer, setPointer] = useState("");
  const first = useRef<HTMLButtonElement>(null);
  useEffect(() => { first.current?.focus(); }, [work.id, card?.status]);
  const act = (action: Exclude<WatchRequest["action"],"list">) => void run({ action, workId: work.id, version: card?.version ?? 0, workVersion: work.version,
    ...(action === "register" ? {path, pointer} : {}) });
  const decide = card?.status === "changed" || card?.status === "paused";
  return <section className="akra-projects akra-guard" id="akra-project-progress" data-testid="akra-guard" data-detail-open="true">
    <div className="akra-line"><b className="akra-grow">{shortLabel(work.project,36)}</b><button className="akra-link" onClick={back}>{t("akra.guard.close")}</button></div>
    <div className="akra-scroll" aria-live="polite">
      <h2>{card ? t(statusLabels[card.status]) : t("akra.guard.watch")}</h2>
      <p>{shortLabel(work.goal,120)}</p>
      {problem ? <p role="alert">{t("akra.guard.failure")}</p> : card ? <>
        <p className="akra-guard-path">{card.path} · {card.pointer}</p>
        <dl><dt>{t("akra.guard.base")}</dt><dd><strong>{displayValue(card.expected)}</strong> · {card.baseline.slice(0,9)}</dd>
          <dt>{t("akra.guard.current")}</dt><dd><strong>{displayValue(card.observed)}</strong> · {card.commit.slice(0,9)} · {new Date(card.checkedAt).toLocaleString()}</dd></dl>
        {decide && <p>{t("akra.guard.scope")}</p>}
        {card.repairsLeft > 0 && <p>{t("akra.guard.remaining",{ count: card.repairsLeft, until: new Date(card.deadline).toLocaleString() })}</p>}
        {["merged","restored","failed"].includes(card.status) && <p>{t("akra.guard.unverified")}</p>}
        {!card.ready && <p className="akra-dim">{t("akra.guard.noBudget")}</p>}
        {(card.status === "healthy" || card.status === "restored") && !card.repairsLeft && card.ready && <details>
          <summary>{t("akra.guard.manage")}</summary>
          <p>{t("akra.guard.limit")}</p>
          <button disabled={busy} onClick={() => act("grant")}>{t("akra.guard.grant")}</button>
        </details>}
        <button className="akra-link" disabled={busy} onClick={() => act("revoke")}>{t("akra.guard.revoke")}</button>
      </> : <>
        <p>{t("akra.guard.register")}</p>
        <label>{t("akra.guard.path")}<input value={path} placeholder="preferences.json" onChange={e => setPath(e.target.value)}/></label>
        <label>{t("akra.guard.pointer")}<input value={pointer} placeholder="/rememberModel" onChange={e => setPointer(e.target.value)}/></label>
      </>}
    </div>
    <div className="akra-options">
      {card?.status === "reconfirm" && <button type="button" ref={first} className="primary" disabled={busy || !card.ready}
        onClick={() => act("reconfirm")}>{t("akra.guard.resume")}</button>}
      {decide && card && <>
        <button type="button" ref={first} className="primary" disabled={busy || !card.ready} onClick={() => act("once")}>{t("akra.guard.once")}</button>
        <button type="button" disabled={busy} onClick={() => act("later")}>{t("akra.guard.later")}</button>
      </>}
      {!problem && !card && <button className="primary" disabled={busy || !path || !pointer} onClick={() => act("register")}>{t("akra.guard.start")}</button>}
      <button disabled={busy} onClick={() => void run({ action: "list" })}>{t("akra.guard.refresh")}</button>
    </div>
  </section>;
}
