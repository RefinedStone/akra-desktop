import { useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";

import type { AssignPart, ProjectKey, ReadResult, SpeechPart, Work } from "../../shared/akraWork";
import { t } from "../../shared/i18n";
import type { AkraSurfaceSource } from "./akraSurface";
import { label, partKey, projectKey, sameProject } from "./manyProjects";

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
    <div className="akra-options">{choices.map((target, index) =>
      <button key={projectKey(target.project)} type="button" disabled={state === "sending"}
        onClick={() => void choose(target)}>{label(target)}{choices.some(c => c !== target && c.name === target.name) && " · " + (index + 1)}</button>)}</div>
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

export type Decision = { id: string; caption: string; body: ReactNode };

export function projectQuestions(parts: ReadResult["parts"], source: AkraSurfaceSource): Decision[] {
  return (parts ?? []).filter(p => p.state === "asking").map(part => ({
    id: "part" + partKey(part), caption: part.text,
    body: <div className="akra-choice" data-testid="akra-part-choice">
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
  node?.focus({ preventScroll: true });
  node?.scrollIntoView({ block: "center", inline: "nearest" });
}

export function DecisionLinks({ decisions }: { decisions: readonly Decision[] }) {
  if (!decisions.length) return null;
  return <nav className="akra-jumps" aria-label={t("akra.many.decide")} data-testid="akra-decisions">
    <b>{t("akra.many.count", { count: decisions.length })}</b>
    {decisions.map(({ id, caption }) => <button key={id} type="button" onClick={() => jump(id)}
      aria-controls={anchor(id)} title={caption}>{caption}</button>)}
  </nav>;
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
  return decisions.map(({ id, caption, body }) =>
    <section className="akra-decision" key={id} id={anchor(id)} tabIndex={-1} aria-label={caption}
      onFocus={() => { focused.current = id; }} onBlur={event => { if (event.relatedTarget) focused.current = null; }}>
      <h3>{caption}</h3>{body}
    </section>);
}
