// 설치된 스킬 패널이다 (#2383, plan 63): 스킬을 찾고, 읽고, 지금 대화에 넣는다. 출처와 업데이트는 스킬의 쪽(`SkillPage`)에 있다.
// 목록의 Codex 행은 `skills/list` 에서, Claude Code 행은 main 이 디스크에서 읽는다. 파일은 main 만 쓴다.
// 이름이나 날짜로 출처를 짐작하지 않는다: 사용자가 연결한 출처만 확인한다.
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";

import { t } from "../../shared/i18n";
import type { SkillsListResponse } from "../../shared/protocol/generated/v2/SkillsListResponse";
import type { CodexSkillInput, SkillActionResult, SkillRow, SkillsBridge } from "../../shared/skills";
import { addToDraft } from "../conversation/addToDraft";
import { Icon } from "../design/icons";
import { MenuItem, PopMenu } from "../design/PopMenu";
import { appendMention, contentDiffers, groupSkills, matchesSkill, type SkillBlock, skillBlock, type SkillConversation, type SkillGroup, skillMention, usableInstall } from "./skillGroups";
import { RUNTIME_LABEL, SkillPage, type SkillWork } from "./SkillPage";
import { SkillRepositoryForm } from "./SkillRepositoryForm";

const PLACES = [["all", t("skills.placeAll")], ["project", t("skills.placeProject")], ["mine", t("skills.placeMine")], ["given", t("skills.placeGiven")]] as const;
type Shown = (typeof PLACES)[number][0] | "updates";
const BLOCK_LABEL: Record<SkillBlock, string> = {
  noConversation: t("skills.blockNoConversation"),
  inClaude: t("skills.blockInClaude"),
  onlyClaude: t("skills.blockOnlyClaude"),
  codexUnknown: t("skills.blockCodexUnknown"),
  off: t("skills.blockOff"),
};

const hasUpdate = ({ installs }: SkillGroup) => installs.some((row) => row.state.status === "updateAvailable");
const checkFailed = ({ installs }: SkillGroup) => installs.some((row) => row.state.status === "checkFailed");
const canCheck = (row: SkillRow) => row.management === "copy" && row.scanError === null && row.entry !== null;
const canLink = (row: SkillRow) => row.management === "copy" && row.scanError === null && row.entry === null;

/** 여러 스킬을 다룬 결과의 글이다. 실패한 것을 성공에 넣지 않는다. */
function resultText(done: "skills.linkedMany" | "skills.checkedMany", results: readonly SkillActionResult[]): string {
  const failed = results.flatMap((result) => result.ok ? [] : [result.message]);
  const text = t(done, { count: results.length - failed.length });
  return failed.length === 0 ? text : `${text} ${t("skills.manyFailed", { count: failed.length, reason: failed[0]! })}`;
}

function SkillLine({ group, use, onOpen }: { group: SkillGroup; use: ReactNode; onOpen(): void }) {
  return (
    <li className="skills-line" data-testid="skill-row" data-skill={group.id} data-off={group.installs.every((row) => row.enabled === false)}>
      <button type="button" className="skills-open" onClick={onOpen} data-testid={`skill-open-${group.name}`}>
        <span className="skills-name">
          <strong>{group.name}</strong>
          <span className="muted">{[...new Set(group.installs.map((row) => RUNTIME_LABEL[row.identity.runtime]))].join(" · ")}</span>
          {hasUpdate(group) && <span className="work-changed" data-testid="skill-update">{t("skills.updateAvailable")}</span>}
          {checkFailed(group) && <span className="work-changed">{t("skills.invalid")}</span>}
        </span>
        {group.path && <span className="muted skill-path">{group.path}</span>}
        <span className="skills-about">{group.description || t("skills.noDescription")}</span>
      </button>
      {use}
    </li>
  );
}

export function SkillsPanel({
  cwd,
  connected,
  conversation,
  skills,
  listCodexSkills,
  onSkillsChanged,
}: {
  /** 프로젝트 범위를 읽을 작업 폴더이다. */
  cwd: string | null;
  connected: boolean;
  /** 화면에 있는 대화이다. */
  conversation: SkillConversation;
  skills: SkillsBridge;
  listCodexSkills(cwd: string | null, forceReload: boolean): Promise<SkillsListResponse>;
  /** `skills/changed` 알림이다: 로컬 파일이 바뀌었다는 신호이다. 원격 업데이트 신호가 아니다. */
  onSkillsChanged(listener: () => void): () => void;
}) {
  const [rows, setRows] = useState<SkillRow[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [codexError, setCodexError] = useState<string | null>(null);
  const [busy, setBusy] = useState<ReadonlySet<string>>(new Set());
  const [messages, setMessages] = useState<Record<string, string>>({});
  const [replaced, setReplaced] = useState<ReadonlySet<string>>(new Set());
  const [notice, setNotice] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [shown, setShown] = useState<Shown>("all");
  const [opened, setOpened] = useState<string | null>(null);
  const [linking, setLinking] = useState(false);
  const [checkingAll, setCheckingAll] = useState(false);
  const generation = useRef(0);

  const load = useCallback(
    async (forceReload: boolean) => {
      generation.current += 1;
      const current = generation.current;
      let codex: CodexSkillInput[] = [];
      let codexFailure: string | null = null;
      try {
        const response = await listCodexSkills(cwd, forceReload);
        codex = response.data.flatMap((entry) => entry.skills.map((skill) => ({ name: skill.name, description: skill.description, path: skill.path, scope: skill.scope, enabled: skill.enabled, pluginId: skill.pluginId })));
      } catch (failure) {
        codexFailure = failure instanceof Error ? failure.message : String(failure);
      }
      try {
        const listed = await skills.list({ cwd, codex });
        if (current !== generation.current) return;
        setRows(listed);
        setError(null);
        setCodexError(codexFailure);
      } catch (failure) {
        if (current === generation.current) setError(failure instanceof Error ? failure.message : String(failure));
      }
    },
    [cwd, skills, listCodexSkills],
  );

  useEffect(() => {
    void load(false);
    return onSkillsChanged(() => void load(false));
  }, [load, onSkillsChanged, connected]);

  const markBusy = (keys: readonly string[], running: boolean) =>
    setBusy((all) => {
      const next = new Set(all);
      for (const key of keys) if (running) next.add(key); else next.delete(key);
      return next;
    });
  const say = (row: SkillRow, message: string) => setMessages((all) => ({ ...all, [row.key]: message }));

  const work: SkillWork = {
    skills,
    busy,
    messages,
    replaced,
    act: async (row, action, replaces = false) => {
      markBusy([row.key], true);
      try {
        const result = await action();
        say(row, result.ok || result.cancelled ? "" : result.message);
        if (result.ok && replaces) setReplaced((keys) => new Set(keys).add(row.key));
        // 파일을 바꾼 뒤에는 Codex 가 캐시 대신 디스크를 다시 읽게 한다.
        await load(result.ok && replaces);
        return result.ok;
      } catch (failure) {
        say(row, failure instanceof Error ? failure.message : String(failure));
        return false;
      } finally {
        markBusy([row.key], false);
      }
    },
    preview: async (row) => {
      markBusy([row.key], true);
      try {
        const result = await skills.preview(row.identity);
        say(row, result.ok ? "" : result.message);
        return result.ok ? result.preview : null;
      } catch (failure) {
        say(row, failure instanceof Error ? failure.message : String(failure));
        return null;
      } finally {
        markBusy([row.key], false);
      }
    },
  };

  const all = rows ?? [];
  const checkAll = async () => {
    const linked = all.filter(canCheck);
    const keys = linked.map(({ key }) => key);
    setNotice(null);
    setCheckingAll(true);
    markBusy(keys, true);
    try {
      setNotice(resultText("skills.checkedMany", await skills.checkAll(linked.map(({ identity }) => identity))));
      await load(false);
    } catch (failure) {
      setNotice(failure instanceof Error ? failure.message : String(failure));
    } finally {
      markBusy(keys, false);
      setCheckingAll(false);
    }
  };

  const groups = groupSkills(all);
  // 업데이트의 수는 찾는 말이나 고른 자리와 관계없이 전체로 센다.
  const updates = groups.filter(hasUpdate).length;
  const place = shown === "updates" && updates === 0 ? "all" : shown;
  const inPlace = (group: SkillGroup, at: Shown) => at === "all" || (at === "updates" ? hasUpdate(group) : group.place === at);
  const listed = groups.filter((group) => inPlace(group, place) && matchesSkill(group, search));
  const blockOf = (group: SkillGroup) => skillBlock(group.installs, conversation, codexError === null);
  const sections = [
    { title: t("skills.usable"), groups: listed.filter((group) => blockOf(group) === null) },
    { title: conversation !== "codex" ? t("skills.title") : codexError === null ? t("skills.notUsable") : t("skills.unknownUsable"), groups: listed.filter((group) => blockOf(group) !== null) },
  ].filter((section) => section.groups.length > 0);
  const page = groups.find(({ id }) => id === opened);

  const useButton = (group: SkillGroup, whole: boolean) => {
    const block = blockOf(group), row = usableInstall(group.installs);
    if (block !== null || !row) return whole && <span className="muted" data-testid="skill-block">{BLOCK_LABEL[block ?? "onlyClaude"]}</span>;
    const differs = contentDiffers(group.installs);
    const label = differs ? t("skills.useCodex") : t(whole ? "skills.useWhole" : "skills.use");
    return (
      <button type="button" className={whole ? "primary" : undefined} aria-label={t("skills.useNamed", { label, name: group.path ? `${group.name} (${group.path})` : group.name })} title={t("skills.useHint")} data-testid="skill-use"
        onClick={() => addToDraft(appendMention, skillMention(row, all))}>{label}</button>
    );
  };

  return (
    <aside className="work-panel skills-panel" data-testid="skills-panel">
      <div className="skills-list" inert={page !== undefined}>
        <div className="skills-tools">
          <input type="search" placeholder={t("skills.findPlaceholder")} aria-label={t("skills.find")} value={search} data-testid="skills-search"
            onChange={(event) => setSearch(event.target.value)} onKeyDown={(event) => {
              if (event.key !== "Escape" || !search || event.nativeEvent.isComposing) return;
              event.preventDefault();
              event.stopPropagation();
              setSearch("");
            }} />
          <PopMenu name={t("skills.manage")} icon="more" testId="skills-menu">{(close) => <>
            <MenuItem testId="skills-refresh" onClick={() => { close(); void load(true); }}>{t("common.refresh")}</MenuItem>
            <MenuItem testId="skills-check-all" disabled={checkingAll || !all.some(canCheck)} onClick={() => { close(); void checkAll(); }}>{t("skills.checkAll")}</MenuItem>
            <MenuItem testId="skills-link-repository" disabled={!all.some(canLink)} onClick={() => { close(); setNotice(null); setLinking(true); }}>{t("skills.linkRepository")}</MenuItem>
          </>}</PopMenu>
        </div>
        <div className="skills-tools">
          <div className="segmented" role="group" aria-label={t("skills.places")}>
            {PLACES.map(([id, label]) => <button key={id} type="button" className={place === id ? "selected" : undefined} aria-pressed={place === id} onClick={() => setShown(id)} data-testid={`skills-place-${id}`}>{label} {groups.filter((group) => inPlace(group, id)).length}</button>)}
          </div>
        </div>
        {updates > 0 && (
          <div className="skills-notice" data-kind="update" data-testid="skills-updates">
            <span>{t("skills.updates", { count: updates })}</span>
            <button type="button" aria-pressed={place === "updates"} onClick={() => setShown(place === "updates" ? "all" : "updates")}>{place === "updates" ? t("skills.showAll") : t("skills.showUpdates")}</button>
          </div>
        )}
        {(checkingAll || notice) && (
          <div className="skills-notice" role="status" data-testid="skills-notice">
            <span>{checkingAll ? t("skills.checking") : notice}</span>
            {!checkingAll && <button type="button" className="icon-button" aria-label={t("skills.closeNotice")} title={t("skills.closeNotice")} onClick={() => setNotice(null)}><Icon name="close" size={13} /></button>}
          </div>
        )}
        {linking && <SkillRepositoryForm rows={all} skills={skills} onClose={() => setLinking(false)} onLinked={(results) => { setLinking(false); setNotice(resultText("skills.linkedMany", results)); void load(false); }} />}
        {error && <div className="error work-section" data-testid="skills-error">{error}</div>}
        {codexError && <p className="muted work-section" data-testid="skills-codex-error">{t("skills.codexUnreadable", { reason: codexError })}</p>}
        {conversation !== "codex" && rows !== null && <p className="muted work-section" data-testid="skills-blocked">{BLOCK_LABEL[conversation === "claude" ? "inClaude" : "noConversation"]}</p>}
        {rows === null && !error && <p className="muted work-section">{t("common.loading")}</p>}
        {rows !== null && listed.length === 0 && <p className="muted work-section" data-testid="skills-none">{t(rows.length === 0 ? "skills.empty" : "skills.noMatch")}</p>}
        {sections.map((section) => (
          <section key={section.title} data-testid="skills-section">
            <h3>{section.title} {section.groups.length}</h3>
            <ul>{section.groups.map((group) => <SkillLine key={group.id} group={group} use={useButton(group, false)} onOpen={() => { setNotice(null); setOpened(group.id); }} />)}</ul>
          </section>
        ))}
      </div>
      {page && <SkillPage key={page.id} group={page} work={work} use={useButton(page, true)} onBack={() => setOpened(null)} />}
    </aside>
  );
}
