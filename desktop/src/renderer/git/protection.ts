import { t } from "../../shared/i18n";

// `akra git protect list` 의 답을 읽는다 (docs/reference/git-protected-destinations.md). 막을지는 Akra 의 명령이 정한다. 화면은 목록만 그린다.
export interface Protection {
  /** 사용자가 목록을 한 번 검토했다. 검토하기 전에는 강제 push 를 거절한다. */
  readonly reviewed: boolean;
  readonly url: string;
  readonly rows: readonly ProtectionRow[];
}

/** `off` 는 자동으로 보호하던 브랜치를 사용자가 해제한 것이다. */
export interface ProtectionRow {
  readonly name: string;
  readonly kind: "automatic" | "added" | "off";
}

const names = (value: unknown): value is string[] => Array.isArray(value) && value.every((name) => typeof name === "string");

export function protectionFrom(raw: string): Protection {
  const value = JSON.parse(raw) as { url?: unknown; automatic?: unknown; policy?: { reviewed?: unknown; rules?: unknown; disabled_automatic?: unknown } } | null;
  const policy = value?.policy;
  if (typeof value?.url !== "string" || !names(value.automatic) || typeof policy?.reviewed !== "boolean" || !names(policy.rules) || !names(policy.disabled_automatic)) {
    throw new Error(t("git.protectionFormat"));
  }
  const { rules, disabled_automatic: disabled } = policy;
  const automatic = value.automatic.filter((name) => !disabled.includes(name));
  const added = rules.filter((name) => !automatic.includes(name));
  const off = value.automatic.filter((name) => disabled.includes(name) && !added.includes(name));
  return {
    reviewed: policy.reviewed,
    url: value.url,
    rows: [
      ...automatic.map((name) => ({ name, kind: "automatic" as const })),
      ...added.map((name) => ({ name, kind: "added" as const })),
      ...off.map((name) => ({ name, kind: "off" as const })),
    ],
  };
}

/** Akra 의 명령이 거절한 이유이다. 아는 이유는 할 일까지 적고, 모르는 이유는 그대로 보인다. */
export function protectionError(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  if (message.includes("must review Akra branch protection")) return t("git.reviewFirst");
  const branch = /destination (\S+) (?:is automatically protected|matches a protected branch rule)/.exec(message)?.[1];
  if (branch) return t("git.isProtected", { branch });
  if (message.includes("operation cancelled or native confirmation unavailable")) return t("git.confirmCancelled");
  if (message.includes("invalid branch protection pattern")) return t("git.patternInvalid");
  return message;
}
