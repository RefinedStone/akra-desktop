// A. 찾기, 잠금, 읽은 수를 한 화면에서 본다.
import { useState } from "react";
import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { Batch, ForgetButton, Name, useSearch } from "../projects";
import { Controls, LOCK, neighbor, Notice, Reading, Screen, SetupActions, SOURCE, useSettings, type Settings } from "../shared";

function List({ data }: { data: Settings }) {
  const { locked, setup, state: { projects } } = data;
  const [onlyLocked, filter] = useState(false);
  const { query, search, matches } = useSearch(projects);
  const rows = onlyLocked ? matches.filter(p => locked.has(p.id)) : matches;
  return <div className="cs-list" data-testid="cs-picker">
    <div className="cs-bar cs-toolbar">
      {search}
      <div className="cs-filter">
        <button aria-pressed={!onlyLocked} onClick={() => filter(false)}>전체 {projects.length}</button>
        <button aria-pressed={onlyLocked} onClick={() => filter(true)}><Icon name="lock" />잠김 {locked.size}</button>
      </div>
    </div>
    <div className="cs-bar cs-caption">
      <strong>{query ? "검색 결과" : "프로젝트"} {rows.length}개</strong>
      <Batch data={data} projects={rows} />
    </div>
    <ul className="cs-scroll" key={query + onlyLocked} aria-label="프로젝트">
      {!rows.length && <li className="cs-empty">{query ? "일치하는 프로젝트가 없어요." : "프로젝트가 없어요."}</li>}
      {rows.map(project => {
        const checked = locked.has(project.id);
        const change = (control: HTMLElement) => {
          if (onlyLocked) {
            const next = neighbor(control) ?? control.closest(".cs-list")?.querySelector<HTMLInputElement>("input[type=search]");
            next?.focus();
          }
          data.change([project]);
        };
        const id = `cs-lock-${project.id}`;
        return <li className="cs-row" key={project.id} data-locked={checked}>
          {setup ? <label className="cs-line">
            <input type="checkbox" checked={checked} onChange={event => change(event.currentTarget)} aria-label={`${project.name} 잠그기`} data-testid={id} />
            <Name project={project} />
            {checked && <strong className="cs-line"><Icon name="lock" />잠김</strong>}
          </label> : <>
            <Icon name={checked ? "lock" : "folder"} />
            <Name project={project} />
            <button aria-label={`${project.name} ${checked ? "잠금 풀기" : "잠그기"}`} onClick={event => change(event.currentTarget)} data-testid={id}>{checked ? "잠금 풀기" : "잠그기"}</button>
            <ForgetButton data={data} project={project} />
          </>}
        </li>;
      })}
    </ul>
  </div>;
}

export function ListSettings({ stage }: VariantProps) {
  const data = useSettings(stage);
  return <Screen data={data}>
    {data.setup ? <><h3>잠글 프로젝트를 고르세요</h3><p>{SOURCE}</p></> : <Reading data={data} />}
    <p className="cs-hint"><Icon name="lock" />{LOCK}</p>
    <Notice data={data} />
    <List key={String(data.setup)} data={data} />
    {data.setup ? <SetupActions data={data} /> : <Controls data={data} />}
  </Screen>;
}
