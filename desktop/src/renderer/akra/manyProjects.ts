import type { AssignPart, ProjectKey, ProjectView, ReadResult, SpeechPart, Work, WorkView } from "../../shared/akraWork";
import { t } from "../../shared/i18n";
import type { KnownContext } from "./contextView";

export const sameProject = (a?: ProjectKey | null, b?: ProjectKey | null) =>
  !!a && !!b && a.id === b.id && a.generation === b.generation;
export const projectKey = (project: ProjectKey) => JSON.stringify([project.id, project.generation]);
export const partKey = (part: SpeechPart) => JSON.stringify([part.id.number, part.id.order, part.version]);

export function owner(projects: readonly ProjectView[], work: Work): ProjectView | undefined {
  return projects.find(p => sameProject(p, work.projectId) && p.workIds.includes(work.id));
}

/** 이름·소속은 work/read가 정한다. 폴더나 예전 일에 적힌 별칭으로 채우지 않는다. */
export function label(project: (Pick<ProjectView, "name"> & Partial<Pick<ProjectView, "reason">>) | undefined): string {
  if (!project) return t("akra.context.unknownProject");
  if (project.reason === "unreadable") return t("akra.context.checkingProject");
  return project.name ?? t("akra.context.locked");
}

/** 탭과 모든 후보가 한 이름표를 쓴다. 같은 이름은 순서나 후보 수와 관계없이 키로 구별한다. */
export function displayProjects(read: ReadResult): ReadResult {
  if (!read.projects) return read;
  const labels = new Map<string, string | null>();
  for (const part of read.parts ?? []) {
    for (const c of part.candidates ?? []) labels.set(projectKey(c.project), c.name);
  }
  for (const p of read.projects) labels.set(projectKey(p), p.name);
  const groups = new Map<string, string[]>();
  for (const [id, name] of labels) {
    if (!name) continue;
    const keys = groups.get(name) ?? [];
    keys.push(id);
    groups.set(name, keys);
  }
  for (const [name, keys] of groups) {
    if (keys.length < 2) continue;
    keys.sort((a, b) => a.localeCompare(b, "en"));
    keys.forEach((id, i) => labels.set(id, name + " · " + (i + 1)));
  }
  const display = (key: ProjectKey, name: string | null) => name === null ? null : labels.get(projectKey(key)) ?? null;
  const projects = read.projects.map(p => ({ ...p, name: display(p, p.name) }));
  const parts = read.parts?.map(part => ({
    ...part, candidates: part.candidates?.map(c => ({ ...c, name: display(c.project, c.name) })),
  }));
  return { ...read, projects, parts };
}

export function projectContext(context: KnownContext, projects: readonly ProjectView[]): KnownContext {
  if (!context || context.stale) return undefined;
  const tabs = new Map(projects.map(p => [p.id, p]));
  const pastAccess = context.projects.map(({ project }) => {
    const tab = tabs.get(project.id);
    // 과거 출처에는 세대가 없다. 잊었다 다시 만난 프로젝트의 옛 글은 열지 않는다.
    const locked = project.locked || project.generation !== 0 ||
      (!!tab && (!sameProject(project, tab) || tab.name === null || tab.reason === "unreadable"));
    return { id: project.id, locked };
  });
  const visible = context.projects.flatMap(row => {
    const tab = tabs.get(row.project.id);
    if (!tab || !sameProject(row.project, tab)) return [];
    return [{ ...row, project: { ...row.project, name: label(tab), locked: row.project.locked || tab.name === null } }];
  });
  const unlocked = new Set(visible.filter(p => !p.project.locked).map(p => p.project.id));
  return { ...context, pastAccess, projects: visible, pieces: context.pieces.filter(row => unlocked.has(row.piece.projectId)) };
}

export function currentAssignment(snapshot: ReadResult, pick: AssignPart): boolean {
  const part = snapshot.parts?.find(p => p.id.number === pick.partId.number && p.id.order === pick.partId.order && p.version === pick.version);
  if (!part) return false;
  if (!pick.previous) return part.state === "asking" && !part.workId &&
    !!part.candidates?.some(c => c.name !== null && sameProject(c.project, pick.project));
  const work = snapshot.works.find(v => v.work.id === part.workId)?.work;
  return part.state === "assigned" && !!work && work.id === pick.previous.workId && work.revision === pick.previous.revision &&
    work.stage !== "done" && work.stage !== "stopped" && sameProject(work.projectId, part.project) &&
    !!owner(snapshot.projects ?? [], work)?.name && !sameProject(part.project, pick.project) &&
    !!snapshot.projects?.some(p => p.name && sameProject(p, pick.project));
}

/** 같은 프로젝트에서는 사람이 마지막으로 말한 일부터. 봇의 완료나 늦은 출처로 바꾸지 않는다. */
export function spokenWorks(snapshot: ReadResult, project: ProjectView | undefined): WorkView[] {
  const spoken = new Map<string, number>();
  for (const part of snapshot.parts ?? []) {
    if (part.workId) spoken.set(part.workId, Math.max(spoken.get(part.workId) ?? 0, part.id.number));
  }
  for (const line of snapshot.said) {
    if (line.who === "me" && line.workId) spoken.set(line.workId, Math.max(spoken.get(line.workId) ?? 0, line.number));
  }
  return snapshot.works.filter(({ work }) => project ? sameProject(project, work.projectId) && project.workIds.includes(work.id) : !work.projectId)
    .sort((a, b) => (spoken.get(b.work.id) ?? 0) - (spoken.get(a.work.id) ?? 0));
}
