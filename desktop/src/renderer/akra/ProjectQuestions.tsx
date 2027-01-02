import { useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";

import type { AssignPart, ProjectKey, ReadResult, SpeechPart, Work } from "../../shared/akraWork";
import { t } from "../../shared/i18n";
import type { AkraSurfaceSource } from "./akraSurface";
import { label, partKey, projectKey, sameProject } from "./manyProjects";
import { shortLabel } from "./focusModel";

type Target = { project: ProjectKey; name: string | null };

/** 성공과 실패 모두 장부를 다시 읽어 확인한다. 탭이나 초안, 다른 조각의 버튼은 건드리지 않는다. */
export function AssignButtons({ part, targets, previous, source }: {
  part: SpeechPart; targets: readonly Target[]; previous: AssignPart["previous"]; source: AkraSurfaceSource;
}) {
  const [state, setState] = useState<"ready" | "sending" | "failed">("ready");
  const choices = targets.filter(target => target.name !== null);
  const choose = async ({ project, name }: Target) => {
    if (state === "sending" || !name) return;
    setState("sending");
    try {
      await source.say({ text: name, workspace: null, assignment: {
        partId: part.id, version: part.version, project: { id: project.id, generation: project.generation }, previous,
      } });
      setState("ready");
    } catch { setState("failed"); }
  };
  return <>
    <div className="akra-options">{choices.map(target =>
      <button key={projectKey(target.project)} type="button" disabled={state === "sending"}
        onClick={() => void choose(target)}>{label(target)}</button>)}</div>
    {targets.length > choices.length && <p className="akra-dim">{t("akra.context.hasLocked")}</p>}
    {!choices.length && <p className="akra-dim">{t("akra.many.noCandidate")}</p>}
    {state === "failed" && <p role="alert">{t("akra.many.assignFailed")}</p>}
  </>;
}

export function Correction({ snapshot, work, source }: { snapshot: ReadResult; work: Work; source: AkraSurfaceSource }) {
  const part = snapshot.parts?.find(p => p.state === "assigned" && p.workId === work.id && sameProject(p.project, work.projectId));
  if (!part || work.stage === "done" || work.stage === "stopped") return null;
  const targets = (snapshot.projects ?? []).filter(p => !sameProject(p, work.projectId)).map(project => ({ project, name: project.name }));
  return <details className="akra-correct" key={partKey(part)} data-testid="akra-correct">
    <summary>{t("akra.many.reassign")}</summary>
    <p className="akra-dim">{t("akra.many.reassignHelp")}</p>
    <AssignButtons part={part} targets={targets} previous={{ workId: work.id, revision: work.revision }} source={source} />
  </details>;
}

export type Decision = { id: string; caption: string; heading?: string; status?: string; body: ReactNode };

export function projectQuestions(parts: ReadResult["parts"], source: AkraSurfaceSource): Decision[] {
  return (parts ?? []).filter(p => p.state === "asking").map(part => ({
    id: "part" + partKey(part), caption: shortLabel(part.text), heading: shortLabel(part.text),
    body: <div className="akra-choice" data-testid="akra-part-choice">
      {shortLabel(part.text) !== part.text && <details className="akra-focus-goal">
        <summary>{t("akra.focus.fullGoal")}</summary><p>{part.text}</p>
      </details>}
      <p>{t("akra.many.projectQuestion")}</p>
      <AssignButtons part={part} targets={part.candidates ?? []} previous={null} source={source} />
    </div>,
  }));
}

function anchor(id: string) {
  return "akra-decision-" + encodeURIComponent(id);
}

function jump(id: string) {
  const node = document.getElementById(anchor(id));
  if (!node) return;
  for (let parent = node.parentElement; parent; parent = parent.parentElement) {
    if (parent instanceof HTMLDetailsElement) parent.open = true;
  }
  node.focus({ preventScroll: true });
  node?.scrollIntoView({ block: "center", inline: "nearest" });
}

export function DecisionLinks({ decisions }: { decisions: readonly Decision[] }) {
  if (!decisions.length) return null;
  if (decisions.length === 1) {
    const { id, heading, caption } = decisions[0]!;
    return <nav className="akra-decision-nav akra-decision-single" aria-label={t("akra.many.decide")} data-testid="akra-decisions">
      <button type="button" onClick={() => jump(id)} aria-controls={anchor(id)}
        aria-label={`${heading ?? caption} · ${t("akra.focus.jump")}`}>{t("akra.many.count", { count: 1 })} · {t("akra.focus.jump")}</button>
    </nav>;
  }
  return <details className="akra-decision-nav" open data-testid="akra-decisions">
    <summary>{t("akra.many.count", { count: decisions.length })}</summary>
    <nav className="akra-jumps" aria-label={t("akra.many.decide")}>
      {decisions.map(({ id, caption, heading }, index) => <button key={id} type="button" onClick={() => jump(id)}
        aria-controls={anchor(id)} aria-label={heading ? `${heading} · ${t("akra.focus.jump")} ${index + 1}` : caption}>
        {caption}{decisions.filter(each => each.caption === caption).length > 1 ? ` · ${index + 1}` : ""}
      </button>)}
    </nav>
  </details>;
}

export function DecisionRows({ decisions, input }: { decisions: readonly Decision[]; input: RefObject<HTMLTextAreaElement | null> }) {
  const focused = useRef<string | null>(null);
  useLayoutEffect(() => {
    if (!focused.current || decisions.some(item => item.id === focused.current)) return;
    focused.current = null;
    if (document.activeElement !== document.body) return;
    if (decisions[0]) jump(decisions[0].id);
    else input.current?.focus({ preventScroll: true });
  }, [decisions, input]);
  return decisions.map(({ id, caption, heading, body }) =>
    <section className="akra-decision" key={id} id={anchor(id)} tabIndex={-1} aria-label={caption}
      onFocus={() => { focused.current = id; }} onBlur={event => { if (event.relatedTarget) focused.current = null; }}>
      <h3>{heading ?? caption}</h3>{body}
    </section>);
}
