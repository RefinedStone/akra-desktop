// 스킬 목록의 규칙이다 (plan 63).
import { describe, expect, it } from "vitest";

import { appendMention, contentDiffers, groupSkills, matchesSkill, skillBlock, skillMention } from "../src/renderer/skills/skillGroups";
import { classifySkill, type SkillRow } from "../src/shared/skills";

const row = (name: string, runtime: "codex" | "claude", more: Partial<SkillRow> & { scope?: SkillRow["identity"]["scope"] } = {}): SkillRow => {
  const { scope = "user", ...rest } = more;
  const installPath = `${scope === "project" ? "/work" : "/home"}/.${runtime}/skills/${name}`;
  return { identity: { runtime, host: "local", scope, installPath }, key: `${runtime}:${scope}:${name}`, name, description: "", management: "copy", enabled: runtime === "codex" ? true : null, localHash: name, scanError: null, entry: null, state: classifySkill(null, name), hasSnapshot: false, ...rest };
};

describe("skill groups", () => {
  it("puts one skill of two tools on one line, and keeps the project copy apart", () => {
    const groups = groupSkills([row("review", "claude"), row("review", "codex", { description: "Reviews." }), row("review", "claude", { scope: "project" }), row("builtin", "codex", { management: "system", scope: "system" })]);
    expect(groups.map(({ id, installs }) => `${id} ${installs.length}`)).toEqual(["given:builtin 1", "mine:review 2", "project:review 1"]);
    expect(groups[1]!.description).toBe("Reviews.");
    expect(matchesSkill(groups[1]!, "REVIEWS codex")).toBe(true);
    expect(matchesSkill(groups[1]!, "deploy")).toBe(false);
  });

  it("keeps two installs of one tool on their own lines, so that each can be read and inserted", () => {
    const plugin = (market: string) => row("helper", "codex", { management: "plugin", key: market, identity: { runtime: "codex", host: "local", scope: "user", installPath: `/plugins/${market}/helper` } });
    const rows = [plugin("one"), plugin("two")];
    const groups = groupSkills(rows);
    expect(groups.map(({ id, path }) => `${id} ${path}`)).toEqual(["one /plugins/one/helper", "two /plugins/two/helper"]);
    expect(groups.map(({ installs }) => skillMention(installs[0]!, rows))).toEqual(["[$helper](/plugins/one/helper/SKILL.md)", "[$helper](/plugins/two/helper/SKILL.md)"]);
  });

  it("compares only the contents that were read", () => {
    expect(contentDiffers([row("a", "codex"), row("a", "claude")])).toBe(false);
    expect(contentDiffers([row("a", "codex"), row("a", "claude", { localHash: "other" })])).toBe(true);
    expect(contentDiffers([row("a", "codex", { localHash: null }), row("a", "claude")])).toBe(false);
  });

  it("says why a skill cannot go into the conversation", () => {
    const codex = [row("a", "codex")], claude = [row("a", "claude")], off = [row("a", "codex", { enabled: false }), row("a", "claude")];
    expect(skillBlock(codex, "codex", true)).toBeNull();
    expect(skillBlock(off, "codex", true)).toBe("off");
    expect(skillBlock(claude, "codex", true)).toBe("onlyClaude");
    // Codex 의 목록을 읽지 못했으면 없다고 하지 않는다.
    expect(skillBlock(claude, "codex", false)).toBe("codexUnknown");
    expect(skillBlock(codex, "claude", true)).toBe("inClaude");
    expect(skillBlock(codex, "none", true)).toBe("noConversation");
  });

  it("writes the plain name only when Codex finds one skill with it", () => {
    const user = row("review", "codex"), project = row("review", "codex", { scope: "project" });
    expect(skillMention(user, [user, row("review", "claude"), { ...project, enabled: false }])).toBe("$review");
    expect(skillMention(user, [user, project])).toBe("[$review](/home/.codex/skills/review/SKILL.md)");
    const windows = { ...user, identity: { ...user.identity, installPath: "C:\\Users\\me\\.codex\\skills\\review" } };
    expect(skillMention(windows, [windows, project])).toBe("[$review](C:\\Users\\me\\.codex\\skills\\review\\SKILL.md)");
  });

  it("keeps the draft", () => {
    expect(appendMention("", "$a")).toBe("$a ");
    expect(appendMention("fix this", "$a")).toBe("fix this $a ");
    expect(appendMention("fix this\n", "$a")).toBe("fix this\n$a ");
  });
});
