// The journal and the v1 wire carry the original strings. The shared goal_criteria fixture
// checks these UI choices against GoalCriterion, including malformed reserved predicates.
type Source = "workspaceFile" | "hostVerification" | "githubCheck" | "userReview";
interface CriterionPolicy {
  source: Source;
  valid: boolean;
  manual: "judgment" | "unavailableFile" | null;
  pull: "merge" | "review" | "optional" | null;
  number?: string;
}

// Rust str::trim includes NEL and excludes BOM, unlike JavaScript trim().
const whitespace = /\p{White_Space}/u;
export function trimCriterion(value: string) {
  let start = 0;
  let end = value.length;
  while (start < end && whitespace.test(value.charAt(start))) start++;
  while (end > start && whitespace.test(value.charAt(end - 1))) end--;
  return value.slice(start, end);
}

const control = /\p{Cc}/u;
const positive = (value: string) => /^\+?\d+$/.test(value) && BigInt(value) > 0n && BigInt(value) <= 18446744073709551615n;
const validPath = (path: string) => !/[\\:]/.test(path) && !control.test(path)
  && path.split("/").every(part => !!part && !part.startsWith("."));
const allowedPath = (value: string) => {
  const path = trimCriterion(value).replace(/\/$/, "");
  return !/[\\:]/.test(path) && !control.test(path)
    && path.split("/").every(part => !!part && part !== "." && part !== ".." && part.toLowerCase() !== ".git");
};

export function criterionPolicy(text: string): CriterionPolicy {
  const separator = text.indexOf(":");
  const prefix = separator < 0 ? "" : text.slice(0, separator);
  const value = text.slice(separator + 1);
  const machine = (source: Source, valid: boolean): CriterionPolicy => ({ source, valid, manual: null, pull: null });
  switch (prefix) {
    case "file":
    case "contains": {
      const colon = value.indexOf(":");
      const valid = prefix === "file" ? validPath(value)
        : colon > 0 && validPath(value.slice(0, colon)) && !!trimCriterion(value.slice(colon + 1));
      return { ...machine("workspaceFile", valid), manual: valid ? "unavailableFile" : null };
    }
    case "changes-only": return machine("workspaceFile", value.split(",").every(allowedPath));
    case "host-check": return machine("hostVerification", /^[\w.-]{1,160}:[\w.-]{1,160}$/.test(value));
    case "ci-check": {
      const colon = value.indexOf(":");
      const check = value.slice(colon + 1);
      return machine("githubCheck", colon > 0 && positive(value.slice(0, colon)) && !!check
        && trimCriterion(check) === check && !control.test(check) && new TextEncoder().encode(check).length <= 160);
    }
    case "pr-merge":
    case "pr-review": {
      const valid = /^[1-9]\d*$/.test(value) && positive(value);
      return { ...machine("githubCheck", valid), pull: prefix === "pr-merge" ? "merge" : "review", number: value };
    }
    default: return { source: "userReview", valid: true, manual: "judgment", pull: "optional" };
  }
}

export const requiresPull = (policy: CriterionPolicy) => policy.pull === "merge" || policy.pull === "review";
