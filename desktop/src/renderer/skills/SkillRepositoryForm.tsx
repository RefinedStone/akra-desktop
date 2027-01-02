// 저장소 하나에서 받은 스킬을 한꺼번에 연결한다 (plan 63). 파일이 모두 같은 것만 미리 고른다: 이름만 같은 것은 사람이 고른다.
import { useState } from "react";

import { t } from "../../shared/i18n";
import type { SkillActionResult, SkillFindResult, SkillRow, SkillsBridge } from "../../shared/skills";
import { RUNTIME_LABEL } from "./SkillPage";

type Found = Extract<SkillFindResult, { ok: true }>;

export function SkillRepositoryForm({ rows, skills, onLinked, onClose }: { rows: readonly SkillRow[]; skills: SkillsBridge; onLinked(results: SkillActionResult[]): void; onClose(): void }) {
  const [repository, setRepository] = useState("");
  const [working, setWorking] = useState<"find" | "link" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [found, setFound] = useState<Found | null>(null);
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const known = (found?.matches ?? []).flatMap((match) => {
    const row = rows.find(({ key }) => key === match.key);
    return row ? [{ ...match, row }] : [];
  });
  const run = async (kind: "find" | "link", action: () => Promise<void>) => {
    setWorking(kind);
    setError(null);
    try {
      await action();
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setWorking(null);
    }
  };
  const find = () => run("find", async () => {
    const result = await skills.find(repository);
    if (!result.ok) {
      setError(result.message);
      return;
    }
    setFound(result);
    setPicked(new Set(result.matches.filter(({ match }) => match === "same").map(({ key }) => key)));
  });
  const link = ({ repository: from, branch }: Found) => run("link", async () => {
    const links = known.filter(({ key }) => picked.has(key));
    onLinked(await skills.linkAll(links.map(({ row, subPath }) => ({ identity: row.identity, source: { repository: from, subPath, policy: { kind: "branch", branch } } }))));
  });
  const toggle = (key: string) => setPicked((keys) => {
    const next = new Set(keys);
    if (!next.delete(key)) next.add(key);
    return next;
  });
  const chosen = known.filter(({ key }) => picked.has(key)).length;
  return (
    <form className="skill-form skill-repository" data-testid="skill-repository-form" onSubmit={(event) => { event.preventDefault(); void find(); }}>
      <label>
        {t("skills.repositoryAsk")}
        <input value={repository} placeholder="owner/name" required autoFocus disabled={working !== null} onChange={(event) => { setRepository(event.target.value); setFound(null); }} data-testid="skill-repository" />
      </label>
      <div className="git-buttons">
        <button type="submit" className={found ? undefined : "primary"} disabled={working !== null} data-testid="skill-find">{working === "find" ? t("skills.finding") : t("skills.findIn")}</button>
        <button type="button" onClick={onClose}>{t("common.close")}</button>
      </div>
      {error && <p className="error" role="alert" data-testid="skill-repository-error">{error}</p>}
      {found && (
        <>
          <p className="muted" role="status" data-testid="skill-found">{known.length === 0 ? t("skills.foundNone", { count: found.others }) : t("skills.found", { count: known.length, others: found.others })}</p>
          {known.length > 0 && (
            <>
              <ul>
                {known.map(({ key, row, match, subPath }) => (
                  <li key={key}>
                    <label title={subPath}>
                      <input type="checkbox" checked={picked.has(key)} disabled={working !== null} onChange={() => toggle(key)} data-testid="skill-pick" data-match={match} /> <strong>{row.name}</strong> <span className="muted">{RUNTIME_LABEL[row.identity.runtime]}</span>{" "}
                      <span className={match === "same" ? "skill-status-latest" : "work-changed"}>{t(match === "same" ? "skills.sameFiles" : "skills.sameName")}</span>
                    </label>
                  </li>
                ))}
              </ul>
              <p className="muted">{t("skills.linkManyHint", { branch: found.branch })}</p>
              <div className="git-buttons">
                <button type="button" className="primary" disabled={chosen === 0 || working !== null} onClick={() => void link(found)} data-testid="skill-link-many">{working === "link" ? t("skills.linking") : t("skills.linkMany", { count: chosen })}</button>
              </div>
            </>
          )}
        </>
      )}
    </form>
  );
}
