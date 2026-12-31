import { useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";

import type { ProjectView, ReadResult, WorkView } from "../../shared/akraWork";
import { t } from "../../shared/i18n";
import { label, projectKey, spokenWorks } from "./manyProjects";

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

function status(project: ProjectView) {
  return t(STATUS[project.reason ?? project.state]);
}

function tabKey(project: ProjectView | undefined) {
  return project ? projectKey(project) : "older";
}

type Selection = { tab: string; work?: string; pinned: boolean };

export function ProjectTabs({ snapshot, busy, editing, stage, children }: {
  snapshot: ReadResult; busy: () => boolean; editing?: string; stage: (view: WorkView) => string;
  children: (view: WorkView | undefined, project: ProjectView | undefined) => ReactNode;
}) {
  const projects = snapshot.projects ?? [];
  const tabs: (ProjectView | undefined)[] = [...projects];
  if (snapshot.works.some(v => !v.work.projectId)) tabs.push(undefined);
  const recent = projects[0];
  const start = projects.find(p => p.id === editing) ?? recent;
  const [choice, setChoice] = useState<Selection>(() => ({ tab: tabKey(start), work: spokenWorks(snapshot, start)[0]?.work.id, pinned: !!editing }));
  const bar = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const matching = tabs.findIndex(p => tabKey(p) === choice.tab);
  const index = Math.max(0, matching);
  const selected = tabs[index];
  const jobs = spokenWorks(snapshot, selected);
  const view = jobs.find(v => v.work.id === choice.work) ?? jobs[0];
  const latest = spokenWorks(snapshot, recent)[0]?.work.id;
  const current = tabKey(selected);
  const stay = () => {
    const node = panel.current;
    return busy() || !!editing || node?.contains(document.activeElement) || !!node?.scrollTop ||
      Array.from(node?.querySelectorAll(".akra-scroll, .akra-table-scroll") ?? []).some(el => el.scrollTop || el.scrollLeft);
  };
  // 새 말의 소속이 정해질 때만 따라간다. 다른 일의 완료·봇의 답은 선택을 바꾸지 않는다.
  useLayoutEffect(() => {
    if (!tabs.length || (choice.pinned && matching >= 0)) return;
    if (choice.tab === tabKey(recent) && choice.work === latest) return;
    if (matching >= 0 && stay()) setChoice({ tab: current, work: view?.work.id, pinned: true });
    else setChoice({ tab: tabKey(recent), work: latest, pinned: false });
  });
  useLayoutEffect(() => {
    const button = bar.current?.querySelector<HTMLElement>('[aria-selected="true"]');
    button?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [current, index]);
  const select = (i: number) => {
    const target = tabs[i];
    setChoice({ tab: tabKey(target), work: spokenWorks(snapshot, target)[0]?.work.id, pinned: true });
  };
  const move = (event: KeyboardEvent<HTMLButtonElement>, i: number) => {
    const next = { ArrowLeft: i - 1, ArrowRight: i + 1, Home: 0, End: tabs.length - 1 }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    const target = (next + tabs.length) % tabs.length;
    select(target);
    bar.current?.querySelectorAll("button")[target]?.focus();
  };
  if (!tabs.length) return null;
  const reason = selected?.reason;
  return <section className="akra-column akra-projects">
    <div className="akra-tab-strip">
      <div className="akra-tabs" role="tablist" aria-label={t("akra.many.tabs")} ref={bar}>
        {tabs.map((tab, i) => <button key={tabKey(tab)} type="button" role="tab" id={"akra-tab-" + i}
          tabIndex={i === index ? 0 : -1} aria-selected={i === index} aria-controls="akra-current-project"
          onClick={() => select(i)} onKeyDown={event => move(event, i)}>
          <span>{tab ? label(tab) : t("akra.many.older")}</span>
          {tab && <small>{status(tab)}{choice.pinned && i === 0 && i !== index && " · " + t("akra.many.recent")}</small>}
        </button>)}
      </div>
      {!!snapshot.others?.count && <span className="akra-dim akra-others">{t("akra.many.others", { count: snapshot.others.count })}
        {!!snapshot.others.working && <small>{t("akra.many.active", { count: snapshot.others.working })}</small>}
      </span>}
    </div>
    <div className="akra-line akra-follow">
      <span className="akra-dim">{t(choice.pinned ? "akra.many.pinned" : "akra.many.latest")}</span>
      {choice.pinned && <button type="button" className="akra-link" data-testid="akra-follow"
        onClick={() => setChoice({ tab: tabKey(recent), work: latest, pinned: false })}>{t("akra.many.follow")}</button>}
    </div>
    <div className="akra-column" id="akra-current-project" role="tabpanel" tabIndex={0} aria-labelledby={"akra-tab-" + index} ref={panel}>
      {jobs.length > 1 && <select className="akra-work-select" data-testid="akra-work-select" aria-label={t("akra.selectWork")}
        value={view?.work.id} onChange={event => setChoice({ tab: current, work: event.target.value, pinned: true })}>
        {jobs.map(job => <option key={job.work.id} value={job.work.id}>{job.work.goal} · {stage(job)}</option>)}
      </select>}
      {reason && <p className="akra-project-hint" role="status" data-testid="akra-project-hint">{t(HELP[reason])}</p>}
      {children(view, selected)}
    </div>
  </section>;
}
