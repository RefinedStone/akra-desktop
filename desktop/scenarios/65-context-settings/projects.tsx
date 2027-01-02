import { useState } from "react";
import { Icon } from "../../src/renderer/design/icons";
import type { Project } from "./core";
import type { Settings } from "./shared";

function normalized(name: string) {
  return name.normalize().replace(/\s/g, "").toLowerCase();
}

export function useSearch(projects: Project[]) {
  const [query, update] = useState("");
  const term = normalized(query);
  const matches = projects.filter(project => normalized(project.name).includes(term));
  const search = <label className="cs-search">
    <Icon name="search" />
    <input aria-label="프로젝트 찾기" type="search" placeholder="프로젝트 이름으로 찾기" value={query} onChange={event => update(event.target.value)} />
  </label>;
  return { query, matches, search };
}

export function ForgetButton({ data, project }: { data: Settings; project: Project }) {
  return <button className="cs-quiet cs-forget" aria-label={`${project.name} 프로젝트 잊기`} data-testid={`cs-forget-${project.id}`}
    onClick={event => data.ask({ kind: "forget", project, trigger: event.currentTarget })}>잊기</button>;
}

export function Name({ project }: { project: Project }) {
  return <span className="cs-name cs-grow">{project.name}<small>대화 {project.talks}개</small></span>;
}

export function Batch({ data, projects }: { data: Settings; projects: Project[] }) {
  if (!data.setup || !projects.length) return null;
  const unlock = projects.every(project => data.locked.has(project.id));
  return <button className="cs-link" onClick={() => data.change(projects)} data-testid={unlock ? "cs-unlock-all" : "cs-lock-all"}>
    {projects.length}개 모두 {unlock ? "풀기" : "잠그기"}
  </button>;
}
