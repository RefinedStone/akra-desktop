// 시안 A · 찾아서 쓰기 먼저: 스킬마다 한 줄이다. 줄에서 바로 대화에 넣고, 누르면 그 스킬의 글을 읽는다. 업데이트는 있을 때에만 위에 알린다.
import { useState } from "react";

import { MenuItem, PopMenu } from "../../../src/renderer/design/PopMenu";
import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { cannotUse, Frame, hasUpdate, LinkRepository, matches, Notice, RUNTIME, Search, type Skill, SkillPage, unlinked, useSkills, UseButton } from "../shared";

const PLACES = { all: "모두", project: "이 프로젝트", mine: "내 스킬", given: "딸려 온 것" } as const;
type Place = keyof typeof PLACES | "updates";

function Row({ skill, onOpen }: { skill: Skill; onOpen(): void }) {
  return <li className={`sk-row${skill.installs.every((row) => row.enabled === false) ? " sk-off" : ""}`}>
    <button type="button" className="sk-open" onClick={onOpen} data-testid={`skill-open-${skill.name}`}>
      <span className="sk-name"><strong>{skill.name}</strong><span className="sk-chip">{skill.installs.map((row) => RUNTIME[row.identity.runtime]).join(" · ")}</span>
        {skill.installs.some(hasUpdate) && <span className="sk-chip sk-warn">업데이트 있음</span>}{skill.installs.some((row) => row.state.status === "checkFailed") && <span className="sk-chip sk-warn">확인하지 못함</span>}</span>
      <span className="sk-one">{skill.description}</span>
    </button>
    <UseButton skill={skill} small />
  </li>;
}

export function SkillsA({ stage }: VariantProps) {
  const skills = useSkills(stage);
  const [query, setQuery] = useState("");
  const [place, setPlace] = useState<Place>("all");
  const [opened, setOpened] = useState<string | null>(null);
  const [linking, setLinking] = useState(false);
  const inPlace = (skill: Skill, at: Place) => at === "all" || (at === "updates" ? skill.installs.some(hasUpdate) : skill.place === at);
  const updates = skills.skills.filter((skill) => inPlace(skill, "updates")).length;
  const shown = skills.skills.filter((skill) => inPlace(skill, place === "updates" && updates === 0 ? "all" : place) && matches(skill, query));
  const page = skills.skills.find(({ id }) => id === opened);
  return <Frame>
    <div className="sk-line"><Search value={query} onChange={setQuery} />
      <PopMenu name="스킬 관리" icon="more" testId="skills-menu">{(close) => <>
        <MenuItem disabled={skills.busy || !skills.rows.some((row) => row.entry)} onClick={() => { close(); skills.checkAll(); }}>업데이트 모두 확인</MenuItem>
        <MenuItem disabled={!skills.rows.some(unlinked)} testId="skills-link" onClick={() => { close(); setLinking(true); }}>받은 저장소 연결…</MenuItem>
      </>}</PopMenu></div>
    <div className="sk-line"><div className="segmented" role="group" aria-label="보일 스킬">{(Object.keys(PLACES) as (keyof typeof PLACES)[]).map((id) => <button key={id} type="button" aria-pressed={place === id} onClick={() => setPlace(id)}>{PLACES[id]} {skills.skills.filter((skill) => inPlace(skill, id)).length}</button>)}</div></div>
    {updates > 0 && <div className="sk-notice" data-kind="update"><span className="sk-grow">업데이트가 있는 스킬 {updates}개</span><button type="button" aria-pressed={place === "updates"} onClick={() => setPlace(place === "updates" ? "all" : "updates")} data-testid="skills-updates">{place === "updates" ? "모두 보기" : "이것만 보기"}</button></div>}
    <Notice skills={skills} />
    {linking && <div className="sk-line"><div className="sk-grow"><LinkRepository skills={skills} onDone={() => setLinking(false)} /></div></div>}
    <div className="sk-list">
      {([["지금 대화에서 쓸 수 있는 스킬", shown.filter((skill) => cannotUse(skill) === null)], ["Claude Code 에만 있거나 꺼진 스킬", shown.filter((skill) => cannotUse(skill) !== null)]] as const).map(([title, group]) => group.length > 0 && <section key={title}>
        <h3>{title} {group.length}</h3>
        <ul>{group.map((skill) => <Row key={skill.id} skill={skill} onOpen={() => { skills.say(null); setOpened(skill.id); }} />)}</ul>
      </section>)}
      {shown.length === 0 && <p className="muted work-section">찾는 스킬이 없습니다.</p>}
    </div>
    {page && <SkillPage key={page.id} skill={page} skills={skills} onBack={() => setOpened(null)} />}
  </Frame>;
}
