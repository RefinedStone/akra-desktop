// 스킬 목록의 규칙이다 (plan 63): 같은 스킬을 한 줄로 묶고, 지금 대화에서 쓸 수 있는지와 넣을 글을 정한다.
import type { SkillRow } from "../../shared/skills";

/** `given` 은 플러그인, 시스템, 관리자가 준 것이다. */
export type SkillPlace = "project" | "mine" | "given";

/** 이름과 자리가 같은 설치들이다. Codex 와 Claude Code 에 같이 있는 스킬은 한 묶음이다. */
export interface SkillGroup {
  id: string;
  name: string;
  description: string;
  place: SkillPlace;
  installs: SkillRow[];
}

function placeOf({ identity, management }: SkillRow): SkillPlace {
  if (identity.scope === "project") return "project";
  return management === "system" || management === "plugin" || management === "admin" ? "given" : "mine";
}

export function groupSkills(rows: readonly SkillRow[]): SkillGroup[] {
  const groups = new Map<string, SkillGroup>();
  for (const row of rows) {
    const place = placeOf(row), id = `${place}:${row.name}`;
    const group = groups.get(id) ?? { id, name: row.name, description: "", place, installs: [] };
    group.installs.push(row);
    group.description ||= row.description;
    groups.set(id, group);
  }
  return [...groups.values()].sort((left, right) => left.name.localeCompare(right.name));
}

/** 설치마다 내용이 다르다. 읽지 않은 설치(읽기 전용)는 모르므로 견주지 않는다. */
export const contentDiffers = (installs: readonly SkillRow[]): boolean => new Set(installs.flatMap(({ localHash }) => localHash ?? [])).size > 1;

/** 글을 넣을 대화이다. `claude` 는 Akra 에서 하는 Claude Code 대화이다. */
export type SkillConversation = "codex" | "claude" | "none";
export type SkillBlock = "noConversation" | "inClaude" | "onlyClaude" | "codexUnknown" | "off";

/** Codex 대화가 쓸 설치이다. */
export const usableInstall = (installs: readonly SkillRow[]): SkillRow | undefined => installs.find((row) => row.identity.runtime === "codex" && row.enabled !== false);

/** 지금 대화에 넣을 수 없는 까닭이다. 넣을 수 있으면 `null` 이다. `codexRead` 는 Codex 의 목록을 읽었는지이다. */
export function skillBlock(installs: readonly SkillRow[], conversation: SkillConversation, codexRead: boolean): SkillBlock | null {
  if (conversation === "none") return "noConversation";
  // Akra 는 Claude Code 를 `--restricted` 로 실행한다. 그 대화가 설치된 스킬을 읽는지 확인하지 않았다 (Q-63-2).
  if (conversation === "claude") return "inClaude";
  if (usableInstall(installs)) return null;
  if (installs.some((row) => row.identity.runtime === "codex")) return "off";
  return codexRead ? "onlyClaude" : "codexUnknown";
}

/**
 * Codex 가 스킬로 읽는 글이다. 켜진 스킬 가운데 이름이 하나뿐일 때만 `$이름` 을 읽는다. 이름이 겹치면 경로로 정한다
 * (openai/codex `codex-rs/skills/src/selection.rs`).
 */
export function skillMention(row: SkillRow, rows: readonly SkillRow[]): string {
  const alone = rows.filter((other) => other.identity.runtime === "codex" && other.enabled !== false && other.name === row.name).length === 1;
  const separator = row.identity.installPath.includes("\\") ? "\\" : "/";
  return alone ? `$${row.name}` : `[$${row.name}](${row.identity.installPath}${separator}SKILL.md)`;
}

/** 쓰던 글 뒤에 한 칸을 띄우고 붙인다. */
export function appendMention(draft: string, mention: string): string {
  return `${draft}${draft === "" || /\s$/.test(draft) ? "" : " "}${mention} `;
}

export function matchesSkill({ name, description, installs }: SkillGroup, search: string): boolean {
  const text = [name, description, ...installs.map((row) => row.identity.installPath)].join(" ").toLowerCase();
  return search.toLowerCase().split(/\s+/).every((word) => text.includes(word));
}
