import { t } from "../../shared/i18n";

// 패널이 보이는 위치와 그 이름이다. 창의 상태를 가져오지 않는다 (node 시험과 순수 함수용).
export type ViewingLocation =
  | { readonly kind: "commit"; readonly cwd: string; readonly commit: string }
  | { readonly kind: "browser"; readonly url: string; readonly title: string | null }
  | { readonly kind: "issue"; readonly provider: string; readonly repositoryId: string; readonly issueId: string; readonly number: number | null };

export function isViewingLocation(value: unknown): value is ViewingLocation {
  if (typeof value !== "object" || value === null) return false;
  const text = (...keys: string[]) => keys.every((key) => typeof (value as Record<string, unknown>)[key] === "string");
  const { kind, title, number } = value as Record<string, unknown>;
  switch (kind) {
    case "commit": return text("cwd", "commit");
    case "browser": return text("url") && (title === null || typeof title === "string");
    case "issue": return text("provider", "repositoryId", "issueId") && (number === null || typeof number === "number");
    default: return false;
  }
}

export function viewingLabel(location: ViewingLocation): string {
  switch (location.kind) {
    case "commit": return t("conversation.viewCommit", { sha: location.commit.slice(0, 12) });
    case "browser": return location.title?.trim() || location.url;
    case "issue": return location.number === null ? t("conversation.viewIssue") : t("conversation.viewIssueNumber", { number: location.number });
  }
}
