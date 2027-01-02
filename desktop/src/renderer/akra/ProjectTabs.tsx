import { useLayoutEffect, useRef, useState, useSyncExternalStore, type KeyboardEvent, type ReactNode } from "react";

import type { ProjectView, ReadResult, WorkView } from "../../shared/akraWork";
import { t } from "../../shared/i18n";
import { label, projectKey, sameProject, spokenWorks } from "./manyProjects";
import { awaitingPullReview, chunkProgress, currentBots, finished, preferredWork, pullNumbers, runningWorks, shortLabel, technicalQuestion, technicalStatus, visibleWork, workTitle } from "./focusModel";
import { hidesText, type KnownContext } from "./contextView";
import { EMPTY_ENGINE_SETTINGS, type EngineDot, type EngineSettingsController } from "../views/engineSettings";

const HELP = {
  place: "akra.many.placeHelp", answer: "akra.many.answerHelp", budget: "akra.many.budgetHelp",
  repository: "akra.many.repositoryHelp", cycleOff: "akra.many.cycleOffHelp",
  notStarted: "akra.many.notStartedHelp", unreadable: "akra.many.unreadableHelp",
} as const;

const STATUS = {
  deciding: "akra.many.deciding", working: "akra.many.working", idle: "akra.many.idle",
  place: "akra.many.place", answer: "akra.many.answer", budget: "akra.many.budget",
  repository: "akra.many.repository", cycleOff: "akra.many.cycleOff",
  notStarted: "akra.many.notStarted", unreadable: "akra.many.unreadable",
} as const;

function answerState(snapshot: ReadResult, project: ProjectView, jobs: readonly WorkView[]): string | null {
  if (project.reason !== "answer" || project.name === null ||
    snapshot.parts?.some(part => part.state === "asking" && sameProject(part.project, project))) return null;
  const pending = jobs.filter(job => !finished(job) && job.work.questions.length > 0);
  if (!pending.length || pending.some(job => job.work.questions.some(question => !technicalQuestion(job, question)))) return null;
  return [...new Set(pending.map(job => t(technicalStatus(job))))].join(" · ");
}

function status(project: ProjectView, technical: string | null) {
  if (project.name === null || project.reason === "unreadable") return label(project);
  return technical ?? t(STATUS[project.reason ?? project.state]);
}

function tabKey(project: ProjectView | undefined) {
  return project ? projectKey(project) : "older";
}

type Selection = { tab: string; work?: string; pinned: boolean };
const noChanges = () => () => undefined;
const noEngineSettings = () => EMPTY_ENGINE_SETTINGS;
const engineLabel = { dot: "akra.focus.dot", codex: "akra.focus.codex", claude: "akra.focus.claude", tunnel: "akra.focus.tunnel" } as const;
const botState = { sending: "akra.bot.sending", thrown: "akra.bot.thrown", looking: "akra.bot.looking", again: "akra.bot.again", quiet: "akra.bot.quiet" } as const;

function WorkSummary({ view, project, context, stage, dots, selected, select }: {
  view: WorkView; project?: ProjectView; context: KnownContext; stage: (view: WorkView) => string;
  dots: readonly EngineDot[]; selected: boolean; select(): void;
}) {
  const blocked = !finished(view) && view.work.budget.sendsLeft === 0;
  if (!visibleWork(view, project)) return <li className="akra-focus-work" data-testid="akra-focus-work">
    <div className="akra-line"><span className="akra-grow">{t("akra.focus.hiddenWork")}</span><span className="akra-state">{stage(view)}</span></div>
    {blocked && <p className="akra-focus-note">{t("akra.focus.budget")}</p>}
  </li>;
  const bots = currentBots(view);
  const decisions = view.work.questions.filter(q => !technicalQuestion(view, q)).length;
  const technical = view.work.questions.length - decisions;
  const pulls = pullNumbers(view, context);
  // dotRoom is the last recorded room, not identity evidence for a new in-flight attempt.
  const lastDot = dots.find(dot => dot.id === view.dotRoom?.dotId);
  const progress = chunkProgress(view);
  const checking = view.work.chunks.filter(c => c.state === "checking" && c.pull && !hidesText(context, view, c.id));
  const pending = checking.find(c => view.work.questions.some(q => !q.decisionId && q.id.startsWith(`${view.work.id}/cycle/${c.id}/`)));
  const waiting = !pending && awaitingPullReview(view, context);
  const lead = pending ?? (waiting ? checking[0] : undefined);
  const summarize = pulls.length > 2;
  const current = new Set(checking.map(c => c.pull!.number));
  const shown = summarize ? pulls.filter(number => current.has(number)) : pulls;
  const history = pulls.filter(number => !shown.includes(number));
  const exhausted = blocked && technical > 0 && !decisions;
  return <li className="akra-focus-work" data-testid="akra-focus-work">
    <button type="button" className="akra-focus-open" aria-pressed={selected} onClick={select}>
      <span className="akra-focus-title" title={workTitle(view, project)}>{lead ? shortLabel(lead.title) : workTitle(view, project)}</span>
      <span className="akra-state" data-testid={waiting ? "akra-focus-review-wait" : undefined}>{exhausted ? t("akra.focus.budget") : pending ? t("akra.focus.decisionCount", { count: decisions }) : waiting ? t("akra.focus.reviewWait") : stage(view)}</span>
    </button>
    {!!progress.total && <progress className="akra-focus-meter" value={progress.merged} max={progress.total} aria-label={t("akra.focus.chunks", progress)} />}
    <div className="akra-focus-meta">
      {blocked && !exhausted && <span data-tone="warn">{t("akra.focus.budget")}</span>}
      {!finished(view) && !!decisions && !pending && <span>{t("akra.focus.decisionCount", { count: decisions })}</span>}
      {!finished(view) && !!technical && !blocked && <span>{t(technicalStatus(view))}</span>}
      {!!progress.total && <span data-testid="akra-focus-chunks">{t("akra.focus.chunks", progress)}</span>}
      {shown.map(number => <span key={number} data-testid="akra-focus-pr">{t("akra.chunk.pull", { number })}</span>)}
    </div>
    {!!history.length && <details className="akra-focus-history"><summary>{t("akra.focus.otherPulls", { count: history.length })}</summary>
      {history.map(number => t("akra.chunk.pull", { number })).join(" · ")}</details>}
    {!finished(view) && !exhausted && <div className="akra-focus-meta" data-testid="akra-focus-assignee">
      {bots.length ? bots.map(bot => <span key={bot.attemptId}>{t(engineLabel[bot.engine])} · {t(`akra.bot.${bot.role}`)} · {t(botState[bot.state as keyof typeof botState])}</span>)
        : !lastDot && !waiting && <span>{t("akra.focus.noBot")}</span>}
      {!!lastDot && <span>{t("akra.focus.lastDot", { name: shortLabel(lastDot.name, 28) })}</span>}
    </div>}
    {!finished(view) && view.work.chunks.filter(chunk => chunk.note && chunk.state !== "merged" && chunk.state !== "dropped" &&
      !hidesText(context, view, chunk.id)).slice(0, 1).map(chunk =>
      <p className="akra-focus-note" key={chunk.id}>{shortLabel(chunk.note!, 100)}</p>)}
  </li>;
}

export function ProjectTabs({ snapshot, busy, editing, stage, children, context, engineSettings, structure, onBack }: {
  snapshot: ReadResult; busy: () => boolean; editing?: string; stage: (view: WorkView) => string;
  context: KnownContext; engineSettings?: EngineSettingsController; structure: boolean; onBack(): void;
  children: (view: WorkView | undefined, project: ProjectView | undefined) => ReactNode;
}) {
  const projects = snapshot.projects ?? [];
  const tabs: (ProjectView | undefined)[] = [...projects];
  if (snapshot.works.some(v => !v.work.projectId)) tabs.push(undefined);
  const recent = projects[0];
  const start = projects.find(p => p.id === editing) ?? recent;
  const [choice, setChoice] = useState<Selection>(() => ({ tab: tabKey(start), work: preferredWork(spokenWorks(snapshot, start))?.work.id, pinned: !!editing }));
  const [detailOpen, setDetailOpen] = useState(!!editing);
  const settings = useSyncExternalStore(engineSettings?.subscribe ?? noChanges, engineSettings?.snapshot ?? noEngineSettings, engineSettings?.snapshot ?? noEngineSettings);
  const bar = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const matching = tabs.findIndex(p => tabKey(p) === choice.tab);
  const index = Math.max(0, matching);
  const selected = tabs[index];
  const jobs = spokenWorks(snapshot, selected);
  const view = jobs.find(v => v.work.id === choice.work) ?? preferredWork(jobs);
  const latest = preferredWork(spokenWorks(snapshot, recent))?.work.id;
  const current = tabKey(selected);
  const showing = detailOpen || structure || !!editing;
  const stay = () => {
    const node = panel.current;
    return busy() || !!editing || node?.contains(document.activeElement) || !!node?.scrollTop ||
      Array.from(node?.querySelectorAll(".akra-scroll, .akra-table-scroll") ?? []).some(el => el.scrollTop || el.scrollLeft);
  };
  // Preserve an explicitly picked work and the existing following behavior; receiving a result never jumps to another project's detail.
  useLayoutEffect(() => {
    if (!tabs.length || (choice.pinned && matching >= 0)) return;
    if (choice.tab === tabKey(recent) && choice.work === latest) return;
    if (matching >= 0 && stay()) setChoice({ tab: current, work: view?.work.id, pinned: true });
    else setChoice({ tab: tabKey(recent), work: latest, pinned: false });
  });
  const select = (i: number, work?: string) => {
    const target = tabs[i];
    setChoice({ tab: tabKey(target), work: work ?? preferredWork(spokenWorks(snapshot, target))?.work.id, pinned: true });
    setDetailOpen(true);
  };
  const move = (event: KeyboardEvent<HTMLButtonElement>, i: number) => {
    const buttons = Array.from(bar.current?.querySelectorAll<HTMLButtonElement>('[role="tab"]') ?? []);
    const at = buttons.findIndex(button => button.id === "akra-tab-" + i);
    const next = { ArrowLeft: at - 1, ArrowRight: at + 1, ArrowUp: at - 1, ArrowDown: at + 1, Home: 0, End: buttons.length - 1 }[event.key];
    if (next === undefined || at < 0) return;
    event.preventDefault();
    const button = buttons[(next + buttons.length) % buttons.length];
    if (!button) return;
    const group = button.closest("details");
    if (group) group.open = true;
    select(Number(button.id.slice("akra-tab-".length)));
    button.focus({ preventScroll: true });
    button.scrollIntoView({ block: "nearest", inline: "nearest" });
  };
  const back = () => {
    setDetailOpen(false);
    setChoice({ tab: tabKey(recent), work: latest, pinned: false });
    onBack();
  };
  if (!tabs.length) return null;
  const groups = tabs.map((project, i) => ({ project, i, jobs: spokenWorks(snapshot, project) }));
  const complete = groups.filter(group => group.jobs.length && group.jobs.every(finished));
  const active = groups.filter(group => !complete.includes(group))
    .sort((a, b) => Number(b.jobs.some(job => !finished(job))) - Number(a.jobs.some(job => !finished(job))));
  const reason = selected?.name !== null && selected?.reason !== "unreadable" ? selected?.reason : null;
  const selectedTechnical = selected && answerState(snapshot, selected, jobs);
  const renderGroup = ({ project, i, jobs }: typeof groups[number]) => {
    const accessible = !project || (project.name !== null && project.reason !== "unreadable");
    const live = jobs.filter(job => !finished(job));
    const ended = jobs.filter(finished);
    const running = live.some(job => !visibleWork(job, project)) ? null : runningWorks(live);
    const technical = project && answerState(snapshot, project, jobs);
    const help = project?.reason && !technical ? t(HELP[project.reason]) : null;
    const renderJob = (job: WorkView) => <WorkSummary key={job.work.id} view={job} project={project}
      context={context} stage={stage} dots={settings.dots}
      selected={showing && i === index && view?.work.id === job.work.id} select={() => select(i, job.work.id)} />;
    return <section className="akra-focus-project" key={tabKey(project)} data-testid="akra-focus-project">
      <button className="akra-focus-project-head" type="button" role="tab" id={"akra-tab-" + i}
        tabIndex={i === index && (!complete.some(group => group.i === index) || showing) || !showing && complete.some(group => group.i === index) && i === active[0]?.i ? 0 : -1} aria-selected={i === index} aria-controls="akra-current-project"
        onClick={() => select(i)} onKeyDown={event => move(event, i)}>
        <span>{project ? label(project) : t("akra.many.older")}</span>
        {project && accessible && <small>{status(project, technical ?? null)}</small>}
      </button>
      {accessible && <>
        {!!jobs.length && <p className="akra-focus-count">{t("akra.focus.activeWorks", { count: live.length })}</p>}
        {!!jobs.length && <p className="akra-focus-count" data-testid="akra-focus-running">{running === null
          ? t("akra.focus.runningUnknown") : t("akra.focus.running", { count: running })}</p>}
        {help && <p className="akra-project-hint" data-testid={!showing && index === i ? "akra-project-hint" : undefined}>{help}</p>}
        {!!live.length && <ul>{live.map(renderJob)}</ul>}
        {!!ended.length && (live.length ? <details className="akra-focus-completed">
          <summary>{t("akra.focus.completed", { count: ended.length })}</summary><ul>{ended.map(renderJob)}</ul>
        </details> : <ul>{ended.map(renderJob)}</ul>)}
      </>}
    </section>;
  };
  return <section className="akra-column akra-projects" id="akra-project-progress" data-detail-open={showing || undefined}>
    <header className="akra-focus-head">
      <h2>{t("akra.focus.overview")}</h2>
      {!!snapshot.others?.count && <span className="akra-dim">{t("akra.many.others", { count: snapshot.others.count })}
        {!!snapshot.others.working && " · " + t("akra.many.active", { count: snapshot.others.working })}</span>}
    </header>
    <div className="akra-focus-list" role="tablist" aria-label={t("akra.many.tabs")} ref={bar}>
      {active.map(renderGroup)}
      {!!complete.length && <details className="akra-focus-completed" data-testid="akra-focus-completed">
        <summary>{t("akra.focus.completed", { count: complete.reduce((n, group) => n + group.jobs.length, 0) })}</summary>
        {complete.map(renderGroup)}
      </details>}
    </div>
    {showing && <div className="akra-column akra-focus-detail" id="akra-current-project" role="tabpanel" tabIndex={0}
      aria-labelledby={"akra-tab-" + index} ref={panel}>
      <div className="akra-line akra-follow">
        <button type="button" className="akra-link" data-testid="akra-follow" onClick={back}>{t("akra.focus.back")}</button>
        <span className="akra-dim">{selected ? label(selected) : t("akra.many.older")}</span>
      </div>
      {jobs.filter(job => visibleWork(job, selected)).length > 1 && <select className="akra-work-select" data-testid="akra-work-select" aria-label={t("akra.selectWork")}
        value={view?.work.id} onChange={event => select(index, event.target.value)}>
        {[...jobs.filter(job => !finished(job)), ...jobs.filter(finished)].filter(job => visibleWork(job, selected)).map(job => <option key={job.work.id} value={job.work.id}>{workTitle(job, selected)} · {stage(job)}</option>)}
      </select>}
      {reason && <p className="akra-project-hint" role="status" data-testid="akra-project-hint">{selectedTechnical ?? t(HELP[reason])}</p>}
      {children(view, selected)}
    </div>}
  </section>;
}
