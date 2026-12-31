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

/** 같은 이름이 두 번 보이면 ID 순으로 번호만 붙인다. 탭 순서가 바뀌어도 구별할 수 있다. */
export function displayProjects(read: ReadResult): ReadResult {
  if (!read.projects) return read;
  const ids = new Map<string, string[]>();
  for (const p of read.projects) {
    if (!p.name) continue;
    const list = ids.get(p.name) ?? [];
    list.push(projectKey(p));
    ids.set(p.name, list);
  }
  for (const group of ids.values()) group.sort();
  const projects = read.projects.map(p => {
    const group = p.name && ids.get(p.name);
    if (!group || group.length < 2) return p;
    return { ...p, name: p.name + " · " + (group.indexOf(projectKey(p)) + 1) };
  });
  return { ...read, projects };
}

export function projectContext(context: KnownContext, projects: readonly ProjectView[]): KnownContext {
  if (!context || context.stale) return undefined;
  const visible = context.projects.flatMap(row => {
    const tab = projects.find(p => sameProject(row.project, p));
    if (!tab) return [];
    return [{ ...row, project: { ...row.project, name: label(tab), locked: row.project.locked || tab.name === null } }];
  });
  const unlocked = new Set(visible.filter(p => !p.project.locked).map(p => p.project.id));
  return { ...context, projects: visible, pieces: context.pieces.filter(row => unlocked.has(row.piece.projectId)) };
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
