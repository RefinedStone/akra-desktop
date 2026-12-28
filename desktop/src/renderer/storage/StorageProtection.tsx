// 고른 폴더를 지우기 전에 볼 점이다. Akra 는 파일을 지우지 않는다. 사람이 탐색기에서 지우기 전에 읽으라고 상세의 위쪽에 둔다.
// 한 줄로 접고, 펼치면 하나씩 뜻과 관측한 근거를 보인다.
import { locale, t } from "../../shared/i18n";
import { REASONS, reasonGroups } from "./storageReasons";
import { evidenceText, type StorageNode } from "./storageTypes";

function observedAt(value: string | number): string {
  const time = new Date(value);
  return Number.isNaN(time.getTime()) ? String(value) : time.toLocaleString(locale());
}

export function StorageProtections({ reasons }: { reasons: StorageNode["protection"] }) {
  const groups = reasonGroups(reasons);
  if (groups.length === 0) return null;
  return <details className="storage-protections" data-testid="storage-protections">
    <summary>{groups.filter(({ kind }) => kind !== "fact" || groups.length === 1).map(({ label, reasons: items }) => t("storage.groupCount", { label, count: items.length })).join(" · ")}</summary>
    {groups.map(({ kind, label, reasons: items }) => <section key={kind} aria-label={label}>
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
  </details>;
}
