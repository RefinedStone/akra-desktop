// plan 63 의 시안 셋이 같이 쓰는 조각이다. 확인, 연결, 바꾸기, 되돌리기는 이 화면 안에서만 바뀐다. 상태는 제품의 규칙(`classifySkill`)이 정한다.
import { lazy, type ReactNode, Suspense, useRef, useState } from "react";

import { addToDraft } from "../../src/renderer/conversation/addToDraft";
import { Markdown } from "../../src/renderer/conversation/Markdown";
import { Icon } from "../../src/renderer/design/icons";
import type { SkillRow } from "../../src/shared/skills";
import { changesOf, contentOf, FOUND, FOUND_OTHERS, linkedRow, REPOSITORY, rowOf, rowsOf } from "./core";
import "./skills.css";

const FileDiff = lazy(() => import("../../src/renderer/skills/SkillFileDiff"));

export const RUNTIME = { codex: "Codex", claude: "Claude Code" } as const;
/** 이름과 자리가 같은 설치를 한 줄로 묶는다. 두 도구에 있는 스킬은 한 줄이다. */
export interface Skill { id: string; name: string; description: string; place: "project" | "mine" | "given"; installs: SkillRow[] }
const placeOf = (row: SkillRow): Skill["place"] => row.identity.scope === "project" ? "project" : row.management === "system" || row.management === "plugin" ? "given" : "mine";
export function groupSkills(rows: readonly SkillRow[]): Skill[] {
  const found = new Map<string, Skill>();
  for (const row of rows) {
    const place = placeOf(row), id = `${place}:${row.name}`;
    const skill = found.get(id) ?? { id, name: row.name, description: row.description, place, installs: [] };
    skill.installs.push(row);
    found.set(id, skill);
  }
  return [...found.values()].sort((left, right) => left.name.localeCompare(right.name));
}
export const hasUpdate = (row: SkillRow) => row.state.status === "updateAvailable";
export const unlinked = (row: SkillRow) => row.management === "copy" && row.entry === null;
export const differs = (skill: Skill) => new Set(skill.installs.map((row) => row.localHash)).size > 1;

export interface Skills {
  rows: SkillRow[];
  skills: Skill[];
  busy: boolean;
  notice: string | null;
  say(text: string | null): void;
  /** 출처를 연결한 것을 모두 다시 확인한다. */
  checkAll(): void;
  link(picked: readonly { name: string; match: "same" | "name" }[]): void;
  replace(row: SkillRow): void;
  undo(row: SkillRow): void;
  copyTo(row: SkillRow): void;
}

export function useSkills(stage: string): Skills {
  const [rows, setRows] = useState(() => rowsOf(stage));
  const [busy, setBusy] = useState(false);
  const [notice, say] = useState<string | null>(null);
  const before = useRef(new Map<string, SkillRow>());
  const put = (next: SkillRow) => setRows((all) => all.map((row) => row.key === next.key ? next : row));
  return {
    rows, skills: groupSkills(rows), busy, notice, say,
    checkAll: () => {
      setBusy(true);
      setTimeout(() => {
        setRows((all) => all.map((row) => row.entry ? rowOf({ ...row, entry: { ...row.entry, lastFailure: null, lastSuccess: row.entry.lastSuccess && { ...row.entry.lastSuccess, at: new Date().toISOString() } } }) : row));
        setBusy(false);
        say("출처를 연결한 스킬을 모두 확인했습니다.");
      }, 700);
    },
    link: (picked) => {
      setRows((all) => all.map((row) => { const found = unlinked(row) && picked.find(({ name }) => name === row.name); return found ? linkedRow(row, found.match) : row; }));
      say(`스킬 ${picked.length}개의 출처를 연결했습니다. 파일은 바꾸지 않았습니다.`);
    },
    replace: (row) => {
      const checked = row.entry!.lastSuccess!;
      before.current.set(row.key, row);
      put(rowOf({ ...row, hasSnapshot: true, localHash: checked.manifestHash, entry: { ...row.entry!, installedCommit: checked.commit, installedManifestHash: checked.manifestHash } }));
      say(`${row.name} 을(를) 바꿨습니다. 열린 대화에 반영됐는지는 알 수 없습니다. 새 대화에서 쓰세요.`);
    },
    undo: (row) => { const old = before.current.get(row.key); if (old) { put(old); say(`${row.name} 을(를) 바꾸기 전으로 되돌렸습니다.`); } },
    copyTo: (row) => {
      const runtime = row.identity.runtime === "codex" ? "claude" as const : "codex" as const;
      const identity = { ...row.identity, runtime, installPath: row.identity.installPath.replace(/\.(codex|agents|claude)\//, runtime === "claude" ? ".claude/" : row.identity.scope === "project" ? ".agents/" : ".codex/") };
      setRows((all) => [...all.filter((each) => each.key !== `${runtime}:${row.identity.scope}:${row.name}`), rowOf({ ...row, identity, key: `${runtime}:${row.identity.scope}:${row.name}`, enabled: runtime === "codex" ? true : null, entry: null, hasSnapshot: false })]);
      say(`${row.name} 을(를) ${RUNTIME[runtime]} 에도 넣었습니다.`);
    },
  };
}

export function Frame({ children }: { children: ReactNode }) {
  return <aside className="work-panel sk" data-testid="skills-look">{children}</aside>;
}

export function Notice({ skills: { notice, say } }: { skills: Skills }) {
  return notice && <div className="sk-notice" role="status"><span className="sk-grow">{notice}</span><button type="button" className="icon-button" aria-label="알림 닫기" onClick={() => say(null)}><Icon name="close" size={13} /></button></div>;
}

/** 열린 대화는 Codex 이다. 그 대화가 쓸 수 없는 까닭이다. 쓸 수 있으면 `null` 이다. */
export function cannotUse(skill: Skill): string | null {
  const codex = skill.installs.find((row) => row.identity.runtime === "codex");
  return !codex ? "지금 대화는 Codex 입니다. 이 스킬은 Claude Code 에만 있습니다." : codex.enabled === false ? "Codex 의 설정에서 꺼진 스킬입니다." : null;
}
/** 작은 단추는 쓸 수 있을 때에만 있다. */
export function UseButton({ skill, small = false }: { skill: Skill; small?: boolean }) {
  const reason = cannotUse(skill);
  const use = () => addToDraft((draft, text) => `${draft}${draft === "" || /\s$/.test(draft) ? "" : " "}${text}`, `$${skill.name} `);
  return small
    ? reason === null && <button type="button" title={`입력창에 $${skill.name} 을 넣습니다`} aria-label={`대화에 넣기: ${skill.name}`} onClick={use} data-testid="skill-use">넣기</button>
    : <><button type="button" className="primary" disabled={reason !== null} onClick={use} data-testid="skill-use">대화에 넣기</button>{reason && <span className="muted">{reason}</span>}</>;
}

/** 버전을 한 마디로 쓴다. */
export function versionText(row: SkillRow): { text: string; tone: "sk-warn" | "sk-ok" | "" } {
  if (row.management !== "copy") return { text: { plugin: "플러그인이 관리", system: "Codex 와 함께 갱신", admin: "관리자가 관리", symlink: "링크 · 원래 폴더에서 관리", git: "git 폴더 · git 으로 관리", external: "Akra 가 모르는 폴더" }[row.management], tone: "" };
  if (!row.entry) return { text: "출처를 모름", tone: "" };
  const changed = row.state.localModified ? " · 내가 고친 곳 있음" : "";
  if (row.state.status === "updateAvailable") return { text: `업데이트 있음${changed}`, tone: "sk-warn" };
  if (row.state.status === "checkFailed") return { text: "확인하지 못함", tone: "sk-warn" };
  if (row.state.status === "baselineUnknown") return { text: "원본과 파일이 다름", tone: "sk-warn" };
  return { text: `최신${changed}`, tone: "sk-ok" };
}
export function Version({ row }: { row: SkillRow }) {
  const { text, tone } = versionText(row);
  return <span className={`sk-chip ${tone}`}>{text}</span>;
}

/** 원본에서 바뀐 것과 바꾸는 단추이다. 첫 파일은 펴 둔다. */
export function Changes({ row, skills, onClose }: { row: SkillRow; skills: Skills; onClose(): void }) {
  return (
    <div className="sk-box" data-testid="skill-changes">
      {row.state.localModified && <p className="sk-warn">내가 고친 곳이 있습니다. 바꾸면 그 고침은 새 파일에 없습니다. 지금 파일은 되돌릴 수 있게 남깁니다.</p>}
      {changesOf(row.name).map((file, index) => (
        <details key={file.path} open={index === 0}>
          <summary><strong>{file.path}</strong> {file.behavior && <span className="sk-chip sk-warn">실행되는 파일</span>}</summary>
          <Suspense fallback={<p className="muted">차이를 읽는 중…</p>}><FileDiff path={file.path} oldText={file.oldText ?? ""} newText={file.newText ?? ""} /></Suspense>
        </details>
      ))}
      <div className="sk-buttons"><button type="button" className="primary" onClick={() => { skills.replace(row); onClose(); }} data-testid="skill-replace">이 내용으로 바꾸기</button><button type="button" onClick={onClose}>취소</button></div>
    </div>
  );
}

/** 저장소 하나를 적으면 그 안의 스킬과 설치한 스킬을 맞춘다. 파일이 같은 것만 미리 고른다: 이름만 같은 것은 사람이 고른다. */
export function LinkRepository({ skills, onDone }: { skills: Skills; onDone(): void }) {
  const waiting = new Set(skills.rows.filter(unlinked).map((row) => row.name));
  const found = FOUND.filter(({ name }) => waiting.has(name));
  const [repository, setRepository] = useState("");
  const [phase, setPhase] = useState<"ask" | "finding" | "found" | "bad">("ask");
  const [picked, setPicked] = useState<ReadonlySet<string>>(() => new Set(found.filter(({ match }) => match === "same").map(({ name }) => name)));
  const toggle = (name: string) => setPicked((now) => { const next = new Set(now); if (!next.delete(name)) next.add(name); return next; });
  return (
    <form className="sk-box" data-testid="skill-link-many" onSubmit={(event) => { event.preventDefault(); if (!/^[\w.-]+\/[\w.-]+$/.test(repository.trim())) { setPhase("bad"); return; } setPhase("finding"); setTimeout(() => setPhase("found"), 600); }}>
      <strong>스킬을 받은 GitHub 저장소</strong>
      <div className="sk-buttons"><input className="sk-grow" value={repository} placeholder={REPOSITORY} aria-label="GitHub 저장소" onChange={(event) => setRepository(event.target.value)} data-testid="skill-repository" /><button type="submit" disabled={phase === "finding"}>{phase === "finding" ? "찾는 중…" : "스킬 찾기"}</button><button type="button" onClick={onDone}>닫기</button></div>
      {phase === "bad" && <p className="error">owner/name 으로 적으세요. 예: {REPOSITORY}</p>}
      {phase === "found" && <>
        <p className="muted">이 PC 에 있는 스킬 {found.length}개를 찾았습니다. 저장소에는 다른 스킬도 {FOUND_OTHERS}개 있습니다.</p>
        <ul>{found.map(({ name, match }) => <li key={name}><label><input type="checkbox" checked={picked.has(name)} onChange={() => toggle(name)} /> <strong>{name}</strong> <span className={`sk-chip ${match === "same" ? "sk-ok" : "sk-warn"}`}>{match === "same" ? "파일이 모두 같음" : "이름만 같음 · 파일이 다름"}</span></label></li>)}</ul>
        <div className="sk-buttons"><button type="button" className="primary" disabled={picked.size === 0} onClick={() => { skills.link(found.filter(({ name }) => picked.has(name))); onDone(); }} data-testid="skill-link-apply">{picked.size}개 연결</button><span className="muted">main 브랜치를 따릅니다. 파일은 바꾸지 않습니다.</span></div>
      </>}
    </form>
  );
}

/** 설치 하나의 버전과 할 수 있는 일이다. */
export function Install({ row, skills }: { row: SkillRow; skills: Skills }) {
  const [open, setOpen] = useState(false);
  return <li>
    <div className="sk-place"><strong>{RUNTIME[row.identity.runtime]}</strong><Version row={row} />{row.enabled === false && <span className="sk-chip">꺼져 있음</span>}
      {hasUpdate(row) && !open && <button type="button" onClick={() => setOpen(true)} data-testid="skill-show-changes">바뀐 것 보기</button>}
      {row.hasSnapshot && <button type="button" onClick={() => skills.undo(row)}>되돌리기</button>}</div>
    <div className="sk-place muted"><code>{row.identity.installPath}</code>{row.entry && <span>{row.entry.source.repository} 에서 받음</span>}</div>
    {open && <Changes row={row} skills={skills} onClose={() => setOpen(false)} />}
  </li>;
}

/** 스킬 하나의 내용이다: 하는 일, 설치된 자리, 본문. */
export function SkillBody({ skill, skills }: { skill: Skill; skills: Skills }) {
  const { body, files } = contentOf(skill.name);
  return <>
    <p>{skill.description}</p>
    <section className="sk-box" aria-label="설치된 자리"><ul>{skill.installs.map((row) => <Install key={row.key} row={row} skills={skills} />)}</ul>{differs(skill) && <p className="sk-chip sk-warn">두 도구에 있는 내용이 서로 다릅니다.</p>}</section>
    <section aria-label="스킬의 글"><Markdown text={body} images={false} /></section>
    <p className="muted">파일 {files.length}개: {files.join(", ")}</p>
  </>;
}

/** 스킬 하나를 패널 전체에서 본다. */
export function SkillPage({ skill, skills, onBack }: { skill: Skill; skills: Skills; onBack(): void }) {
  return <section className="sk-cover" aria-label="스킬의 내용" data-testid="skill-page">
    <div className="work-header"><button type="button" onClick={onBack}>목록</button><strong className="sk-grow">{skill.name}</strong></div>
    <Notice skills={skills} />
    <div className="sk-body"><div className="sk-buttons"><UseButton skill={skill} /></div><SkillBody skill={skill} skills={skills} /></div>
  </section>;
}

export function Search({ value, onChange }: { value: string; onChange(value: string): void }) {
  return <input type="search" className="skill-search" placeholder="하려는 일이나 이름으로 찾기" aria-label="스킬 찾기" value={value} onChange={(event) => onChange(event.target.value)} data-testid="skill-find" />;
}
export const matches = (skill: Skill, query: string) => query.toLowerCase().split(/\s+/).filter(Boolean).every((word) => `${skill.name} ${skill.description}`.toLowerCase().includes(word));
