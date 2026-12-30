// B. 평소에는 읽은 수와 잠금 요약만 본다. 관리할 때 두 목록 사이로 프로젝트를 옮긴다.
import { useState } from "react";
import { Icon } from "../../../src/renderer/design/icons";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import type { Project } from "../core";
import { Batch, ForgetButton, Name, useSearch } from "../projects";
import { Controls, LOCK, Notice, Reading, Screen, SetupActions, SOURCE, useSettings, type Settings } from "../shared";

function Column({ data, rows, locked }: { data: Settings; rows: Project[]; locked: boolean }) {
  const label = locked ? "잠김" : "함께 쓰기";
  return <section className="cs-column" data-locked={locked}>
    <div className="cs-bar cs-caption">
      <strong className="cs-line"><Icon name={locked ? "lock" : "folder"} />{label} {rows.length}개</strong>
      <Batch data={data} projects={rows} />
    </div>
    <ul className="cs-scroll" aria-label={label}>
      {!rows.length && <li className="cs-empty">{locked ? "여기에 잠근 프로젝트가 모여요." : "표시할 프로젝트가 없어요."}</li>}
      {rows.map(project => <li className="cs-row" key={project.id}>
        <Name project={project} />
        <button className="cs-move" onClick={() => data.change([project])} aria-label={`${project.name} ${locked ? "잠금 풀기" : "잠그기"}`} data-testid={`cs-lock-${project.id}`}>
          {locked ? <><Icon name="minus" />풀기</> : <><Icon name="plus" />잠그기</>}
        </button>
        {!data.setup && <ForgetButton data={data} project={project} />}
      </li>)}
    </ul>
  </section>;
}

function Board({ data, startLocked }: { data: Settings; startLocked: boolean }) {
  const { state, setup, locked } = data;
  const [side, switchTo] = useState(startLocked);
  const { query, search, matches } = useSearch(state.projects);
  const left = matches.filter(project => !locked.has(project.id));
  const right = matches.filter(project => locked.has(project.id));
  return <>
    <h2>{setup ? "어떤 프로젝트를 잠글까요?" : "프로젝트 관리"}</h2>
    {setup && <p>{SOURCE}</p>}
    <p className="cs-hint"><Icon name="lock" />{LOCK}</p>
    <Notice data={data} />
    <div className="cs-bar cs-toolbar">
      {search}
      <span>{query ? `검색 결과 ${matches.length}개` : `전체 ${state.projects.length}개`}</span>
    </div>
    <div className="cs-filter cs-switch">
      <button aria-pressed={!side} onClick={() => switchTo(false)}>함께 쓰기 {left.length}</button>
      <button aria-pressed={side} onClick={() => switchTo(true)} data-testid="cs-locked"><Icon name="lock" />잠김 {right.length}</button>
    </div>
    <div className="cs-board" data-side={side} key={query} data-testid="cs-picker">
      <Column data={data} locked={false} rows={left} />
      <Column data={data} locked={true} rows={right} />
    </div>
    {setup ? <SetupActions data={data} /> : <div className="cs-bar cs-bottom">
      <strong>잠긴 프로젝트 {locked.size}개</strong>
      <button className="cs-primary" onClick={() => data.showManage(false)}>완료</button>
    </div>}
  </>;
}

function Overview({ data }: { data: Settings }) {
  const { state, locked } = data;
  const names = state.projects.filter(p => locked.has(p.id)).slice(0, 3).map(p => p.name);
  return <div className="cs-overview">
    <Reading data={data} />
    <Notice data={data} />
    <div className="cs-bar">
      <div className="cs-grow">
        <h3>프로젝트 {state.projects.length}개 중 {locked.size}개 잠김</h3>
        <p>{names.join(", ")}{locked.size > 3 && ` 외 ${locked.size - 3}개`}</p>
      </div>
      <button onClick={() => data.showManage(true)} data-testid="cs-manage">프로젝트 관리 <Icon name="chevronRight" /></button>
    </div>
    <p className="cs-hint"><Icon name="lock" />{LOCK}</p>
    <Controls data={data} />
  </div>;
}

export function BoardSettings({ stage }: VariantProps) {
  const data = useSettings(stage);
  const open = data.setup || data.manage;
  return <Screen data={data} wide={open}>
    {open ? <Board data={data} startLocked={stage === "풀기"} /> : <Overview data={data} />}
  </Screen>;
}
