// 폴더를 지우기 전에 볼 점이다. Akra 는 파일을 지우지 않는다. 사람이 직접 지우기 전에 읽으라고 할 일 바로 위에 둔다.
// 짧은 글이 먼저이고, 펼치면 하나씩 뜻과 관측한 근거를 보인다.
import { locale, t } from "../../shared/i18n";
import { REASONS, reasonGroups } from "./storageReasons";
import { evidenceText, type StorageNode } from "./storageTypes";

/** 이 폴더가 무엇인지 말하는 관측이다. 확인할 일이 아니다. */
const IDENTITY = new Set(["linked_worktree", "main_checkout"]);
/** 지금 누가 쓰는 중이라는 관측이다. 늘 앞세운다. 저장소 안의 폴더에서는 이것만 이 폴더의 볼 점이다. */
const IN_USE = new Set(["active_session", "repository_active_session", "git_operation_locked"]);
const has = ({ protection }: StorageNode, code: string) => protection.find(reason => reason.code === code);
const titles = (repository: StorageNode, kind: "check" | "unknown") => reasonGroups(repository.protection).filter(group => group.kind === kind)
  .flatMap(group => group.reasons).filter(({ code }) => !IDENTITY.has(code)).map(({ code }) => ({ code, title: REASONS[code]?.title ?? t("storage.otherCheck") }));

export const branchOf = (node: StorageNode): string | null => has(node, "branch")?.detail ?? null;
/** 이 폴더를 비우기 전에 볼 점과, 이 폴더가 든 저장소의 나머지 점이다. */
export function concerns(node: StorageNode, repository: StorageNode): { mine: string[]; others: string[] } {
  const checks = titles(repository, "check"), own = node.id === repository.id;
  const mine = [...checks.filter(({ code }) => IN_USE.has(code)), ...checks.filter(({ code }) => own && !IN_USE.has(code))];
  return { mine: mine.map(({ title }) => title), others: checks.filter(check => !mine.includes(check)).map(({ title }) => title) };
}

function observedAt(value: string | number): string {
  const time = new Date(value);
  return Number.isNaN(time.getTime()) ? String(value) : time.toLocaleString(locale());
}

export function StorageProtections({ node, repository }: { node: StorageNode; repository: StorageNode }) {
  const { mine, others } = concerns(node, repository), unknowns = titles(repository, "unknown");
  const own = node.id === repository.id;
  return <div className="storage-repository" data-testid="storage-protections">
    <span><strong>{!own ? t("storage.insideOf", { name: repository.name }) : has(node, "linked_worktree") ? t("storage.isWorktree") : has(node, "main_checkout") ? t("storage.isRepository") : t("storage.isGitFolder")}</strong> <span className="muted">{branchOf(repository)}</span></span>
    {mine.map(title => <span key={title} className="storage-warn">{title}</span>)}
    {others.length > 0 && <span className="muted">{t("storage.repositoryChecks", { list: others.join(", ") })}</span>}
    {unknowns.length > 0 && <span className="muted">{t("storage.notCheckedList", { list: unknowns.map(({ title }) => title).join(", ") })}</span>}
    <details><summary>{t("storage.allEvidence", { count: repository.protection.length })}</summary>
      {reasonGroups(repository.protection).map(({ kind, label, reasons: items }) => <section key={kind} aria-label={label}>
        <h4>{label}</h4>
        <ul>{items.map((reason, index) => {
          const known = REASONS[reason.code];
          return <li key={index} data-reason={reason.code}><details>
            <summary>{known?.title ?? t("storage.otherCheck")}{reason.code === "branch" && ` ${reason.detail}`}</summary>
            {known && <p>{known.description}</p>}
            <p className="muted">{[reason.detail && t("storage.evidence", { detail: evidenceText(reason) }), t("storage.seenAt", { time: observedAt(reason.observed_at) })].filter(Boolean).join(" · ")}</p>
          </details></li>;
        })}</ul>
      </section>)}
    </details>
  </div>;
}
