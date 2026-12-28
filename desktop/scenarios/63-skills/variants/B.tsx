// 시안 B · 최신으로 유지하기 먼저: 스킬을 할 일로 나눈다. 바뀐 내용을 그 자리에서 보고 바꾼다. 출처는 저장소 하나로 여럿을 한꺼번에 연결한다.
import { type ReactNode, useState } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import type { SkillRow } from "../../../src/shared/skills";
import { Changes, Frame, hasUpdate, LinkRepository, matches, Notice, RUNTIME, Search, SkillPage, unlinked, useSkills, UseButton, Version, type Skills } from "../shared";

function Group({ title, note, rows, open, children }: { title: string; note: string; rows: readonly SkillRow[]; open: boolean; children: ReactNode }) {
  return rows.length === 0 ? null : <details className="sk-group" open={open}><summary>{title} {rows.length} <span className="sk-chip">{note}</span></summary>{children}</details>;
}
function Item({ row, skills, onOpen }: { row: SkillRow; skills: Skills; onOpen(): void }) {
  const [open, setOpen] = useState(false);
  const skill = skills.skills.find(({ installs }) => installs.some((each) => each.key === row.key))!;
  return <div className="sk-item">
    <div className="sk-head"><button type="button" className="work-link sk-grow" onClick={onOpen} data-testid={`skill-open-${row.name}`}><strong>{row.name}</strong> <span className="sk-chip">{RUNTIME[row.identity.runtime]}</span></button><Version row={row} />
      {hasUpdate(row) && !open && <button type="button" onClick={() => setOpen(true)} data-testid="skill-show-changes">바뀐 것 보기</button>}{row.hasSnapshot && <button type="button" onClick={() => skills.undo(row)}>되돌리기</button>}<UseButton skill={skill} small /></div>
    <span className="sk-one">{row.entry?.lastFailure?.message ?? row.description}</span>
    {open && <Changes row={row} skills={skills} onClose={() => setOpen(false)} />}
  </div>;
}

export function SkillsB({ stage }: VariantProps) {
  const skills = useSkills(stage);
  const [query, setQuery] = useState("");
  const [opened, setOpened] = useState<string | null>(null);
  const [linking, setLinking] = useState(false);
  const known = new Set(skills.skills.filter((skill) => matches(skill, query)).flatMap(({ installs }) => installs.map(({ key }) => key)));
  const rows = skills.rows.filter(({ key }) => known.has(key));
  const attention = rows.filter((row) => row.management === "copy" && ["updateAvailable", "checkFailed", "baselineUnknown"].includes(row.state.status));
  const waiting = rows.filter(unlinked), fixed = rows.filter((row) => row.management !== "copy"), fresh = rows.filter((row) => row.entry && !attention.includes(row));
  const items = (list: readonly SkillRow[]) => list.map((row) => <Item key={row.key} row={row} skills={skills} onOpen={() => setOpened(row.key)} />);
  const page = skills.skills.find(({ installs }) => installs.some((row) => row.key === opened));
  const linked = skills.rows.filter((row) => row.entry).length;
  return <Frame>
    <div className="sk-line"><span className="sk-grow"><strong>{linked === 0 ? "업데이트를 볼 수 있는 스킬이 없습니다" : attention.length === 0 ? "모두 최신입니다" : `볼 것 ${attention.length}개`}</strong> <span className="sk-chip">{linked === 0 ? "받은 저장소를 알려 주면 새 버전을 확인합니다" : `출처를 아는 스킬 ${linked}개`}</span></span>
      {linked > 0 && <button type="button" disabled={skills.busy} onClick={skills.checkAll} data-testid="skills-check-all">{skills.busy ? "확인 중…" : "모두 확인"}</button>}</div>
    <div className="sk-line"><Search value={query} onChange={setQuery} /></div>
    <Notice skills={skills} />
    <div className="sk-list">
      <Group title="볼 것" note="" rows={attention} open>{items(attention)}</Group>
      <Group title="출처를 모르는 스킬" note="새 버전이 있는지 모릅니다" rows={waiting} open={linked === 0 || query !== ""}>
        <div className="sk-line">{linking ? <div className="sk-grow"><LinkRepository skills={skills} onDone={() => setLinking(false)} /></div> : <button type="button" className={linked === 0 ? "primary" : undefined} onClick={() => setLinking(true)} data-testid="skills-link">받은 저장소 연결…</button>}</div>
        {items(waiting)}
      </Group>
      <Group title="최신" note="" rows={fresh} open>{items(fresh)}</Group>
      <Group title="다른 곳에서 관리" note="플러그인, 링크, git 폴더" rows={fixed} open={query !== ""}>{items(fixed)}</Group>
    </div>
    {page && <SkillPage key={page.id} skill={page} skills={skills} onBack={() => setOpened(null)} />}
  </Frame>;
}
