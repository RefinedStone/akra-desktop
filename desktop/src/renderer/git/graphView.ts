import { t } from "../../shared/i18n";

type ViewStorage = {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
};

export interface GraphFilter {
  readonly branch: { readonly kind: "all" | "local" | "thread" } | { readonly kind: "branch"; readonly name: string };
  readonly author: string;
  readonly path: string;
  readonly message: string;
  readonly hide: boolean;
}
export const ALL_HISTORY: GraphFilter = { branch: { kind: "all" }, author: "", path: "", message: "", hide: false };

export const branchName = (ref: string): string => ref.replace(/^refs\/(heads|remotes)\//, "");

/** 지금 걸린 필터를 한 줄로 쓴다. 커밋을 거르는 것이 없으면 null 이다. */
export function filterSummary({ branch, author, path, message, hide }: GraphFilter): string | null {
  const branches = { all: "", local: t("git.myBranches"), thread: t("git.threadBranch") };
  const parts = [branch.kind === "branch" ? t("git.filterBranch", { branch: branchName(branch.name) }) : branches[branch.kind],
    path && t("git.filterPath", { path }), author && t("git.filterAuthor", { author }), message && t("git.filterMessage", { message })].filter(Boolean);
  return parts.length === 0 ? null : [...parts, hide && t("git.matchesOnly")].filter(Boolean).join(" · ");
}

const key = (cwd: string) => "akra.git.graph-view.v1:" + cwd;

function readBranch(value: unknown): GraphFilter["branch"] | null {
  if (!value || typeof value !== "object" || !("kind" in value)) return null;
  switch (value.kind) {
    case "all":
    case "local":
    case "thread":
      return { kind: value.kind };
    case "branch":
      return "name" in value && typeof value.name === "string" && /^(refs\/heads\/|refs\/remotes\/).+/.test(value.name)
        ? { kind: "branch", name: value.name }
        : null;
    default: return null;
  }
}

/** Only explicitly applied criteria are preferences. Rows, selections and cursors are never saved. */
export function readGraphView(cwd: string | null, storage: () => ViewStorage): GraphFilter {
  if (!cwd) return ALL_HISTORY;
  try {
    const raw = storage().getItem(key(cwd));
    if (!raw) return ALL_HISTORY;
    const view: unknown = JSON.parse(raw);
    if (!view || typeof view !== "object" || !("branch" in view)) return ALL_HISTORY;
    const branch = readBranch(view.branch);
    if (!branch || !("author" in view) || typeof view.author !== "string"
        || !("path" in view) || typeof view.path !== "string"
        || !("message" in view) || typeof view.message !== "string"
        || !("hide" in view) || typeof view.hide !== "boolean") return ALL_HISTORY;
    return { branch, author: view.author, path: view.path, message: view.message, hide: view.hide };
  } catch { return ALL_HISTORY; } // Storage can be disabled or contain an earlier invalid value.
}

export function saveGraphView(cwd: string, view: GraphFilter, storage: () => ViewStorage): void {
  try {
    if (view === ALL_HISTORY) storage().removeItem(key(cwd));
    else storage().setItem(key(cwd), JSON.stringify(view));
  } catch { /* An unavailable preference store must not block a graph read. */ }
}
