// 사람의 확인 창의 글을 커널이 보낸 값으로 만든다 (plan 60 §4.3).
// 모르는 값이 하나라도 있으면 undefined 이다. 그때는 커널의 영어 글을 그대로 묻는다: 값을 빼고 묻지 않는다.
import { type Key, kernelTextOf, t } from "../shared/i18n";
import type { ConfirmationDisplay } from "../shared/issueConfirmationProcess";
import type { IssueConfirmationPhrase, IssueConfirmationText } from "../shared/kernel-protocol/generated";

type Kind = IssueConfirmationText["kind"];
type Of<K extends Kind> = Extract<IssueConfirmationText, { kind: K }>;
type Delivery = NonNullable<Of<"decision">["delivery"]>;
type Criterion = Of<"decision">["criteria"][number];

type Shape = "text" | "count" | "flag" | "list" | "record";
/** `|null` 은 null 일 수 있는 값이고, `?` 는 커널이 빼고 보낼 수도 있는 값이다. */
type Field = Shape | `${Shape}|null` | `${Shape}?`;

/** 값의 이름과 모양 전부이다. 이름이 빠지거나 남으면 tsc 가 실패한다. */
const FIELDS: { [K in Kind]: Record<Exclude<keyof Of<K>, "kind">, Field> } = {
  comment_request: { issue_id: "text", comment_id: "text", author_id: "text", request: "text" },
  binding_resume: { binding_id: "text", level: "text" },
  mode: { from: "text|null", to: "text" },
  autonomy: { from: "text", to: "text", cap: "text" },
  criterion_waiver: { task_title: "text", criterion_id: "text", acceptance_revision: "count", reason: "text" },
  decision: { question: "record", label: "record", effect: "record", delivery: "record|null", criteria: "list" },
};
const PHRASE: Record<keyof IssueConfirmationPhrase, Field> = { text: "text", code: "text|null" };
const DELIVERY: Record<keyof Delivery, Field> = { base_commit_sha: "text", source_commit_sha: "text", changed_files: "count", changed_lines: "count|null", reasons: "list" };
const CRITERION: Record<keyof Criterion, Field> = { id: "text", scenario: "text", channel: "text", essential: "flag", verification_recipe: "text?" };
const SHAPES: Record<Shape, (value: unknown) => boolean> = {
  text: (value) => typeof value === "string",
  count: (value) => Number.isSafeInteger(value) && (value as number) >= 0,
  flag: (value) => typeof value === "boolean",
  list: Array.isArray,
  record: (value) => typeof value === "object" && value !== null && !Array.isArray(value),
};

const REASON: Record<Delivery["reasons"][number], Key> = { protected_path: "main.reviewProtectedPath", diff_too_large: "main.reviewTooLarge", binary_diff: "main.reviewBinary" };
const CHANNEL: Record<Exclude<Criterion["channel"], "http">, Key> = { command: "kernel.channelCommand", data: "kernel.channelData", screen: "kernel.channelScreen" };
const RECIPE: Record<NonNullable<Criterion["verification_recipe"]>, Key> = {
  git_diff_check_v1: "main.recipeDiff", repo_git_grep_v1: "main.recipeGrep", repo_snapshot_test_v1: "main.recipeSnapshot", repo_declared_command_v1: "main.recipeCommand",
};
const MODE: Record<Of<"mode">["to"], Key> = { off: "main.observeOff", observe: "main.observeOn" };
const LEVEL: Record<Of<"autonomy">["to"], true> = { off: true, observe: true, propose: true, gated: true, auto: true };
const REQUEST: Record<Of<"comment_request">["request"], true> = { hold: true, release: true, retriage: true, approve: true };

export function confirmationText(value: unknown): ConfirmationDisplay | undefined {
  try {
    const kind = (value as IssueConfirmationText).kind;
    if (!Object.hasOwn(FIELDS, kind)) return undefined;
    known(value, { kind: "text", ...FIELDS[kind] });
    return written(value as IssueConfirmationText);
  } catch {
    return undefined;
  }
}

function written(value: IssueConfirmationText): ConfirmationDisplay {
  switch (value.kind) {
    case "comment_request":
      return {
        message: t("main.confirmComment"),
        detail: t("main.confirmCommentDetail", { issue: value.issue_id, comment: value.comment_id, author: value.author_id, request: named(REQUEST, value.request) }),
        confirm_label: t("main.confirmCommentButton"),
      };
    case "binding_resume":
      return {
        message: t("main.confirmResume"), detail: t("main.confirmResumeDetail", { binding: value.binding_id, level: named(LEVEL, value.level) }),
        confirm_label: t("main.confirmResumeButton"),
      };
    case "mode": {
      const to = text(MODE, value.to);
      const detail = t("main.confirmObserveDetail", { from: value.from != null ? text(MODE, value.from) : t("main.observeDefault"), to });
      return value.to === "observe" ? { message: t("main.confirmObserve"), detail, confirm_label: t("main.confirmObserveButton") }
        : { message: t("main.confirmObserveOff"), detail, confirm_label: t("main.confirmObserveOffButton") };
    }
    case "autonomy": {
      const detail = t("main.confirmLevelDetail", { from: named(LEVEL, value.from), to: named(LEVEL, value.to), cap: named(LEVEL, value.cap) });
      const consent = value.to === "gated" ? `\n${t("main.confirmLevelGated")}` : value.to === "auto" ? `\n${t("main.confirmLevelAuto")}` : "";
      return { message: t("main.confirmLevel"), detail: detail + consent, confirm_label: t("main.confirmLevelButton") };
    }
    case "criterion_waiver":
      return {
        message: t("main.confirmWaiver"),
        detail: t("main.confirmWaiverDetail", { task: value.task_title, criterion: value.criterion_id, revision: value.acceptance_revision, reason: value.reason }),
        confirm_label: t("main.confirmWaiverButton"),
      };
    case "decision": {
      const label = phrase(value.label);
      const parts = [t("main.confirmChoice", { label, effect: phrase(value.effect) })];
      if (value.delivery) parts.push(delivery(value.delivery));
      if (value.criteria.length > 0) parts.push(t("main.confirmCriteria"), ...value.criteria.map(criterion));
      return { message: phrase(value.question), detail: parts.join("\n\n"), confirm_label: label };
    }
  }
}

function phrase(value: IssueConfirmationPhrase): string {
  known(value, PHRASE);
  return value.code != null ? kernelTextOf(`issueDecision.${value.code}`, value.text) : value.text;
}

function delivery(value: Delivery): string {
  known(value, DELIVERY);
  return t("main.confirmDelivery", {
    base: value.base_commit_sha, source: value.source_commit_sha, files: value.changed_files, lines: value.changed_lines ?? t("main.linesUnknown"),
    reasons: value.reasons.map((reason) => text(REASON, reason)).join(", "),
  });
}

function criterion(value: Criterion): string {
  known(value, CRITERION);
  return t("main.confirmCriterion", {
    id: value.id, scenario: value.scenario, channel: value.channel === "http" ? "HTTP" : text(CHANNEL, value.channel),
    essential: value.essential ? t("main.essentialYes") : t("main.essentialNo"),
    recipe: value.verification_recipe != null ? text(RECIPE, value.verification_recipe) : t("main.recipeNone"),
  });
}

function known(value: unknown, fields: Readonly<Record<string, Field>>): void {
  if (!SHAPES.record(value) || Object.keys(value as object).some((key) => !Object.hasOwn(fields, key))) throw new Error("unknown value");
  for (const [key, field] of Object.entries(fields)) {
    const sent = (value as Record<string, unknown>)[key];
    const absent = field.endsWith("?") ? sent == null : field.endsWith("|null") && sent === null;
    if (!absent && !SHAPES[field.replace(/\?$|\|null$/, "") as Shape](sent)) throw new Error("wrong value");
  }
}

function text<C extends string>(table: Record<C, Key>, code: C): string {
  if (!Object.hasOwn(table, code)) throw new Error("unknown code");
  return t(table[code] as "main.observeOff");
}

/** 수준과 요청은 커널의 이름 그대로 보인다. 예: `Propose`. */
function named<C extends string>(table: Record<C, true>, code: C): string {
  if (!Object.hasOwn(table, code)) throw new Error("unknown code");
  return code[0]!.toUpperCase() + code.slice(1);
}
