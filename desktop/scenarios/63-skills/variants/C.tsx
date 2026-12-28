// 시안 C · 도구마다 비교하기 먼저: 줄은 스킬이고 칸은 Codex 와 Claude Code 이다. 어느 도구에 없고, 무엇이 서로 다른지 한 표에서 본다.
import { Fragment, lazy, Suspense, useState } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import type { SkillRow, SkillRuntime } from "../../../src/shared/skills";
import { changesOf } from "../core";
import { differs, Frame, LinkRepository, matches, Notice, RUNTIME, Search, type Skill, SkillPage, type Skills, unlinked, useSkills, UseButton, versionText } from "../shared";

const FileDiff = lazy(() => import("../../../src/renderer/skills/SkillFileDiff"));
const TITLES = { project: "이 프로젝트", mine: "내 스킬", given: "딸려 온 것" } as const;

function Cell({ row }: { row: SkillRow | undefined }) {
  if (!row) return <span className="muted">없음</span>;
  const { text, tone } = versionText(row);
  return <span className={tone} title={row.identity.installPath}>{row.enabled === false ? "꺼져 있음" : row.management !== "copy" ? "있음" : row.entry ? text : "있음"}</span>;
}

function Detail({ skill, skills, onOpen }: { skill: Skill; skills: Skills; onOpen(): void }) {
  const [comparing, setComparing] = useState(false);
  const only = skill.installs.length === 1 && skill.place !== "given" ? skill.installs[0]! : null;
  const change = changesOf(skill.name)[0]!;
  return <div className="sk-box">
    <p>{skill.description}</p>
    <div className="sk-buttons"><UseButton skill={skill} /><button type="button" onClick={onOpen} data-testid="skill-open">글 읽기</button>
      {differs(skill) && <button type="button" aria-pressed={comparing} onClick={() => setComparing(!comparing)} data-testid="skill-compare">두 내용 비교</button>}
      {only && <button type="button" onClick={() => skills.copyTo(only)} data-testid="skill-copy">{RUNTIME[only.identity.runtime === "codex" ? "claude" : "codex"]} 에도 넣기</button>}</div>
    {comparing && <><p className="muted">왼쪽은 Codex, 오른쪽은 Claude Code 입니다.</p><Suspense fallback={<p className="muted">차이를 읽는 중…</p>}><FileDiff path={change.path} oldText={change.oldText ?? ""} newText={change.newText ?? ""} /></Suspense>
      <div className="sk-buttons">{skill.installs.map((row) => <button key={row.key} type="button" onClick={() => { skills.copyTo(row); setComparing(false); }}>{RUNTIME[row.identity.runtime]} 의 것으로 맞추기</button>)}</div></>}
  </div>;
}

export function SkillsC({ stage }: VariantProps) {
  const skills = useSkills(stage);
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<string | null>(null);
  const [opened, setOpened] = useState<string | null>(null);
  const [linking, setLinking] = useState(false);
  const page = skills.skills.find(({ id }) => id === opened);
  const at = (skill: Skill, runtime: SkillRuntime) => skill.installs.find((row) => row.identity.runtime === runtime);
  return <Frame>
    <div className="sk-line"><Search value={query} onChange={setQuery} />{skills.rows.some(unlinked) && <button type="button" aria-expanded={linking} onClick={() => setLinking(!linking)} data-testid="skills-link">저장소 연결…</button>}{skills.rows.some((row) => row.entry) && <button type="button" disabled={skills.busy} onClick={skills.checkAll}>{skills.busy ? "확인 중…" : "모두 확인"}</button>}</div>
    <Notice skills={skills} />
    {linking && <div className="sk-line"><div className="sk-grow"><LinkRepository skills={skills} onDone={() => setLinking(false)} /></div></div>}
    <div className="sk-table"><table>
      <thead><tr><th>스킬</th><th>Codex</th><th>Claude Code</th></tr></thead>
      <tbody>{(Object.keys(TITLES) as (keyof typeof TITLES)[]).map((place) => {
        const shown = skills.skills.filter((skill) => skill.place === place && matches(skill, query));
        return shown.length > 0 && <Fragment key={place}><tr><td colSpan={3} className="muted">{TITLES[place]} {shown.length}</td></tr>{shown.map((skill) => <Fragment key={skill.id}>
          <tr aria-selected={selected === skill.id}><td><button type="button" title={skill.description} onClick={() => setSelected(selected === skill.id ? null : skill.id)} data-testid={`skill-select-${skill.name}`}><strong>{skill.name}</strong>{differs(skill) && <span className="sk-chip sk-warn"> 내용이 다름</span>}</button></td><td><Cell row={at(skill, "codex")} /></td><td><Cell row={at(skill, "claude")} /></td></tr>
          {selected === skill.id && <tr className="sk-detail"><td colSpan={3}><Detail skill={skill} skills={skills} onOpen={() => { skills.say(null); setOpened(skill.id); }} /></td></tr>}
        </Fragment>)}</Fragment>;
      })}</tbody>
    </table></div>
    {page && <SkillPage key={page.id} skill={page} skills={skills} onBack={() => setOpened(null)} />}
  </Frame>;
}
