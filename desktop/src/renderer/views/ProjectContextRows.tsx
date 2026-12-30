// 설정에서 프로젝트 맥락을 켜고, 잠그고, 잊는 자리이다 (plan 65 V2, #4589). 고른 시안은 `scenarios/65-context-settings` 의 A 이다.
import { type MouseEvent, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";

import { locale, t } from "../../shared/i18n";
import type { ListedProject, Project } from "../../shared/projectContext";
import { useAkraSurface } from "../akra/akraSurface";
import { askConfirm } from "../design/askConfirm";
import { Icon } from "../design/icons";
import { type ContextSettings, type ContextView, openContextSettings, phaseOf, useContextLink } from "./projectContextSettings";
import type { SettingRow } from "./SettingsDialog";
import "./projectContext.css";

const noChanges = () => () => undefined;
const nothing = () => null;

/** 상태에 답한 로컬 Gateway 가 있을 때만 한 줄이 있다. */
export function useProjectContextRows(): SettingRow[] {
  const link = useContextLink((state) => state.link);
  const [source, setSource] = useState<ContextSettings | null>(null);
  useEffect(() => {
    if (!link) return;
    const opened = openContextSettings(link);
    setSource(opened);
    window.addEventListener("focus", opened.refresh);
    return () => {
      window.removeEventListener("focus", opened.refresh);
      opened.dispose();
      setSource(null);
      // Gateway 는 바뀐 것을 아직 알리지 않는다. 뒤의 Akra 화면이 방금 잠근 이름이나 잊은 글을 계속 보이지 않게 한다.
      void useAkraSurface.getState().source?.context?.refresh();
    };
  }, [link]);
  const view = useSyncExternalStore(source?.subscribe ?? noChanges, source?.getSnapshot ?? nothing);
  if (!link || !source || !view) return [];
  return [{ id: "project-context", group: "chat", label: t("projectContext.title"), hint: t("projectContext.source"), words: t("projectContext.words"),
    control: <>
      <span className="muted" data-testid="context-state">{view.unread ? t("projectContext.unsure") : view.status.enabled ? t("common.on") : t("common.off")}</span>
      <Panel source={source} view={view} />
    </> }];
}

/** 사라질 줄의 옆 줄에서 처음 누를 수 있는 것이다. */
function neighbor(control: Element): HTMLElement | null {
  const row = control.closest("li");
  return (row?.nextElementSibling ?? row?.previousElementSibling)?.querySelector<HTMLElement>("input:enabled, button:enabled") ?? null;
}

function Panel({ source, view }: { source: ContextSettings; view: ContextView }) {
  const box = useRef<HTMLDivElement>(null);
  const pressed = useRef<{ control: Element; next: HTMLElement | null } | null>(null);
  // 누른 단추가 사라지면 키보드가 옆 줄이나 이 자리의 첫 단추에서 이어진다. 사람이 옮긴 포커스는 가져오지 않는다.
  useLayoutEffect(() => {
    if (!pressed.current || pressed.current.control.isConnected) return;
    const { next } = pressed.current;
    pressed.current = null;
    if (document.activeElement !== document.body) return;
    (next?.isConnected ? next : box.current!.querySelector<HTMLElement>("input:enabled, button:enabled"))?.focus();
  });
  const remember = (event: MouseEvent) => {
    const control = (event.target as Element).closest("button, input");
    if (control) pressed.current = { control, next: neighbor(control) };
  };
  const { status: { enabled, progress }, picks, note, doing } = view;
  const busy = doing !== null || undefined;
  const waiting = doing === "turnOff" ? t("projectContext.turningOff") : doing === "forget" ? t("projectContext.forgetting") : doing === "clear" ? t("projectContext.clearing") : null;
  const turnOff = async () => { if (!busy && await askConfirm(t("projectContext.offConfirm"), t("projectContext.turnOff"))) void source.turnOff(); };
  const clear = async () => { if (!busy && await askConfirm(t("projectContext.clearConfirm", { count: progress.readTalks }), t("projectContext.clearAction"))) void source.clear(); };
  return <div className="context-settings" ref={box} onClickCapture={remember} data-testid="context-settings">
    {view.unread && <div className="context-bar" role="alert">
      <span>{t("projectContext.unread")}</span>
      <button type="button" onClick={() => void source.refresh()} data-testid="context-retry-read">{t("common.retry")}</button>
    </div>}
    {!enabled && !picks && <Intro source={source} view={view} />}
    {enabled && <Reading source={source} view={view} />}
    {!enabled && picks && <strong>{t("projectContext.choose")}</strong>}
    {(enabled || picks) && <p className="context-note"><Icon name="lock" />{t("projectContext.lockHint")}</p>}
    {waiting ? <p role="status">{waiting}</p> : note && <p role={note.failed ? "alert" : "status"} data-testid="context-note">{note.text}</p>}
    {(enabled || picks) && <Projects key={String(enabled)} source={source} view={view} />}
    {!enabled && picks && <div className="context-bar context-end">
      <strong data-testid="context-picked">{t("projectContext.picked", { count: picks.size })}</strong>
      <button type="button" aria-disabled={busy} onClick={source.cancel} data-testid="context-cancel">{t("common.cancel")}</button>
      <button type="button" className="button primary" aria-disabled={busy} disabled={!view.projects} onClick={() => void source.turnOn()} data-testid="context-turn-on">
        {doing === "turnOn" ? t("projectContext.turningOn") : t("projectContext.turnOn")}
      </button>
    </div>}
    {enabled && <div className="context-bar context-end">
      <button type="button" aria-disabled={busy} disabled={progress.readTalks === 0} onClick={() => void clear()} data-testid="context-clear"><Icon name="trash" size={14} />{t("projectContext.clear")}</button>
      <button type="button" aria-disabled={busy} onClick={() => void turnOff()} data-testid="context-turn-off">{t("projectContext.turnOff")}</button>
    </div>}
  </div>;
}

function Intro({ source, view: { status: { progress } } }: { source: ContextSettings; view: ContextView }) {
  // 처음 값이 아니면 켠 적이 있다.
  const returning = progress.state !== "reading" || progress.totalTalks > 0;
  return <>
    <p>{t("projectContext.why")}</p>
    <p className="context-note"><Icon name="lock" />{returning ? t("projectContext.kept") : t("projectContext.first")}</p>
    <div><button type="button" className="button primary" onClick={source.begin} data-testid="context-begin">{t("projectContext.begin")}<Icon name="chevronRight" size={14} /></button></div>
  </>;
}

const PHASES = {
  reading: { label: "projectContext.reading", button: "projectContext.pause" },
  retrying: { label: "projectContext.reading", button: "projectContext.pause" },
  paused: { label: "projectContext.paused", button: "projectContext.resume" },
  failed: { label: "projectContext.partly", button: "common.retry" },
  cleared: { label: "projectContext.noCopy", button: "projectContext.readAgain" },
  done: { label: "projectContext.done", button: null },
} as const;

function Reading({ source, view: { status, doing } }: { source: ContextSettings; view: ContextView }) {
  const phase = phaseOf(status);
  if (phase === "off") return null;
  const { readTalks, failedTalks, totalTalks } = status.progress;
  const { label, button } = PHASES[phase];
  const hint = phase === "reading" ? t("projectContext.readingHint") : phase === "retrying" ? t("projectContext.retrying", { count: failedTalks })
    : phase === "paused" ? t("projectContext.pausedHint") : phase === "failed" ? t("projectContext.partlyHint", { count: failedTalks }) : null;
  return <section className="context-reading" data-phase={phase} aria-label={t("projectContext.progress")} data-testid="context-reading">
    <div className="context-bar">
      <div>
        <strong role="status">{t(label)}</strong>
        <p data-testid="context-count">{t("projectContext.count", { count: readTalks, total: totalTalks.toLocaleString(locale()) })}</p>
      </div>
      {button && <button type="button" aria-disabled={doing !== null || undefined} onClick={() => void source.setReading(phase !== "reading" && phase !== "retrying")} data-testid="context-read">{t(button)}</button>}
    </div>
    <progress max={totalTalks || 1} value={readTalks} aria-label={t("projectContext.progress")} />
    {hint && <p>{hint}</p>}
    {failedTalks > 0 && (phase === "reading" || phase === "paused") && <p data-testid="context-failed">{t("projectContext.unreadTalks", { count: failedTalks })}</p>}
  </section>;
}

const searchable = (name: string) => name.normalize().replace(/\s/g, "").toLowerCase();
const pathOf = ({ places: [place] }: Project) => place?.kind === "folder" ? place.path : place?.workspace ?? "";

function Projects({ source, view: { projects: read, picks, status: { enabled }, doing, unread } }: { source: ContextSettings; view: ContextView }) {
  const [query, setQuery] = useState("");
  const [onlyLocked, setOnlyLocked] = useState(false);
  if (!read && unread) return null;
  const projects = read ?? [];
  const busy = doing !== null || undefined;
  const isLocked = ({ project }: ListedProject) => project.locked || !!picks?.has(project.id);
  const matches = projects.filter(({ project }) => searchable(project.name).includes(searchable(query)));
  const rows = onlyLocked ? matches.filter(isLocked) : matches;
  const names = new Map<string, number>();
  for (const { project } of projects) names.set(project.name, (names.get(project.name) ?? 0) + 1);
  /** 이름은 폴더의 이름이라 겹칠 수 있다. 겹치면 폴더도 보인다: 다른 프로젝트를 잠그거나 잊지 않게 한다. */
  const pathShown = (project: Project) => names.get(project.name)! > 1 ? pathOf(project) : "";
  const nameOf = (project: Project) => pathShown(project) ? `${project.name} (${pathShown(project)})` : project.name;
  const open = rows.filter(({ project }) => !project.locked).map(({ project }) => project.id);
  const allPicked = open.every((id) => picks?.has(id));
  const forget = async ({ project, talks }: ListedProject) => {
    if (!busy && await askConfirm(t("projectContext.forgetConfirm", { name: nameOf(project), count: talks }), t("projectContext.forgetAction"))) void source.forget(project);
  };
  return <div className="context-projects">
    {!enabled && projects.some(({ project }) => project.locked) && <p>{t("projectContext.lockedHint")}</p>}
    <div className="context-bar">
      <input type="search" aria-label={t("projectContext.search")} placeholder={t("projectContext.search")} value={query} onChange={(event) => setQuery(event.target.value)} data-testid="context-search" />
      {read && <div className="segmented">
        <button type="button" className={onlyLocked ? undefined : "selected"} aria-pressed={!onlyLocked} onClick={() => setOnlyLocked(false)} data-testid="context-all">{t("projectContext.all", { count: projects.length })}</button>
        <button type="button" className={onlyLocked ? "selected" : undefined} aria-pressed={onlyLocked} onClick={() => setOnlyLocked(true)} data-testid="context-locked"><Icon name="lock" size={12} />{t("projectContext.locked", { count: projects.filter(isLocked).length })}</button>
      </div>}
    </div>
    {!read && <p role="status">{t("projectContext.loading")}</p>}
    {read && <div className="context-bar context-caption">
      <strong>{query ? t("projectContext.found", { count: rows.length }) : t("projectContext.projects", { count: rows.length })}</strong>
      {!enabled && open.length > 0 && <button type="button" className="context-link" aria-disabled={busy} onClick={() => source.pick(open, !allPicked)} data-testid="context-pick-all">
        {allPicked ? t("projectContext.unlockAll", { count: open.length }) : t("projectContext.lockAll", { count: open.length })}
      </button>}
    </div>}
    {read && <ul key={query + String(onlyLocked)} aria-label={t("projectContext.list")}>
      {rows.length === 0 && <li className="empty-row">{query ? t("projectContext.noMatch") : t("projectContext.none")}</li>}
      {rows.map((each) => {
        const { project, talks } = each, locked = isLocked(each), name = nameOf(project);
        const text = <span className="context-name">{project.name}<small>{t("projectContext.talks", { count: talks })}{pathShown(project) && ` · ${pathShown(project)}`}</small></span>;
        const id = `context-lock-${project.id}`;
        return <li key={project.id} data-locked={locked} data-testid="context-project">
          {enabled ? <>
            <Icon name={locked ? "lock" : "folder"} />
            {text}
            <button type="button" aria-disabled={busy} aria-label={`${name} ${locked ? t("projectContext.unlock") : t("projectContext.lock")}`} onClick={() => void source.lock(project, !locked)} data-testid={id}>{locked ? t("projectContext.unlock") : t("projectContext.lock")}</button>
            <button type="button" className="ghost" aria-disabled={busy} aria-label={`${name} ${t("projectContext.forgetAction")}`} onClick={() => void forget(each)} data-testid={`context-forget-${project.id}`}>{t("projectContext.forget")}</button>
          </> : <label className="context-pick">
            <input type="checkbox" checked={locked} disabled={project.locked || busy} onChange={(event) => source.pick([project.id], event.target.checked)} aria-label={`${name} ${project.locked ? t("projectContext.alreadyLocked") : t("projectContext.lock")}`} data-testid={id} />
            {text}
            {locked && <strong><Icon name="lock" size={14} />{project.locked ? t("projectContext.alreadyLocked") : t("projectContext.willLock")}</strong>}
          </label>}
        </li>;
      })}
    </ul>}
  </div>;
}
