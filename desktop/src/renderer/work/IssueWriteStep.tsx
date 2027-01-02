// 새 이슈와 이슈 고치기의 첫 단계이다 (plan 55): 제목과 템플릿의 섹션마다 칸이 있다. 고칠 것은 그 칸에 적는다. 가리기는 마지막으로 글을 고른 칸의 선택을 쓴다.
import { useRef, type ReactNode } from "react";
import { t } from "../../shared/i18n";
import { Icon } from "../design/icons";
import {
  addSpan, validationErrorText, type IssueDraftField, type IssueDraftOpened, type IssueDraftPreview, type IssueDraftSpan, type IssueDraftValidationError, type IssueSpanClass,
} from "./issueDraft";
import { ACTION_LABEL, CLASS_LABEL, TemplateProblem } from "./IssueDraftFields";
import { sectionStart, type IssueSection } from "./issueSections";

export interface IssueWriting {
  title: string;
  sections: IssueSection[];
  spans: IssueDraftSpan[];
}

type TextInput = HTMLInputElement | HTMLTextAreaElement;
/** 글을 고른 칸이다. `section` 이 null 이면 제목이다. */
interface Area { input: TextInput; section: number | null }

const ERROR_LABEL: Partial<Record<IssueDraftValidationError["kind"], string>> = { empty: t("work.empty"), missing: t("work.closeBlock"), invalid_format: t("work.wrongFormat") };

/** 바닥 막대의 안내이다. */
export function writingStatus(draft: IssueDraftPreview | null, strict: boolean, canReview: boolean, action: "create" | "publish"): { text: string; warn: boolean } {
  if (!draft) return { text: t("work.checkingNow"), warn: false };
  if (draft.status === "needs_confirmation") return { text: t("work.chooseHandling", { count: draft.spanIndexes.length }), warn: true };
  if (draft.status === "invalid_span") return { text: t("work.spanInvalid", { number: draft.spanIndex + 1 }), warn: true };
  if (draft.validatorAbsent) return { text: action === "create" ? t("work.noValidatorCreate") : t("work.noValidatorPublish"), warn: true };
  const count = draft.errors.length;
  if (count > 0) return strict ? { text: t("work.toFix", { count }), warn: true } : { text: t("work.fillRequired", { count }), warn: false };
  if (canReview) return { text: action === "create" ? t("work.canCreate") : t("work.canPublish"), warn: false };
  return { text: action === "create" ? t("work.cannotCreate") : t("work.cannotPublish"), warn: true };
}

export function IssueWriteStep({ opened, writing, body, preview, strict, disabled, onTitle, onSection, onSpans, onNotice }: {
  opened: Pick<IssueDraftOpened, "template" | "spanActions">;
  writing: IssueWriting;
  body: string;
  preview: IssueDraftPreview | null;
  /** 처음 연 빈 칸을 잘못이라고 하지 않는다. 쓰기 시작했거나 다음으로 가려고 한 뒤에 알린다. */
  strict: boolean;
  disabled: boolean;
  onTitle(value: string): void;
  onSection(index: number, value: string): void;
  onSpans(spans: IssueDraftSpan[]): void;
  onNotice(message: string | null): void;
}) {
  const area = useRef<Area | null>(null);
  const { title, sections, spans } = writing;
  const { template, spanActions } = opened;
  const errors = preview?.status === "ready" ? preview.errors : [];
  const needsDecision = preview?.status === "needs_confirmation" ? preview.spanIndexes : [];
  const whole = sections[0]?.label === null;
  const mark = (error: IssueDraftValidationError | undefined): ReactNode =>
    error && (strict ? <b>{ERROR_LABEL[error.kind] ?? validationErrorText(error)}</b> : <i>{t("work.required")}</i>);
  const mask = (kind: IssueSpanClass | null) => {
    const at = area.current;
    const field: IssueDraftField = at?.section == null ? "title" : "body";
    const offset = at?.section == null ? 0 : sectionStart(sections, at.section);
    const next = at && addSpan(spans, {
      field, start: offset + (at.input.selectionStart ?? 0), end: offset + (at.input.selectionEnd ?? 0), class: kind, decision: null,
    });
    onNotice(next ? null : t("work.chooseTextFirst"));
    if (next) onSpans(next);
  };

  return <>
    <TemplateProblem template={template} />
    <label className="issue-create-field"><span>{t("common.title")}{mark(errors.find((error) => error.field === "title"))}</span>
      <input spellCheck value={title} disabled={disabled} onFocus={(event) => { area.current = { input: event.currentTarget, section: null }; }}
        onChange={(event) => onTitle(event.target.value)} data-testid="issue-draft-title" /></label>
    {sections.map(({ label, value }, index) => {
      const input = template.requiredInputs.find((each) => each.label.trim() === label);
      const common = {
        value, disabled, spellCheck: true, "data-testid": whole ? "issue-draft-body" : "issue-create-section",
        onFocus: (event: { currentTarget: TextInput }) => { area.current = { input: event.currentTarget, section: index }; },
        onChange: (event: { target: { value: string } }) => onSection(index, event.target.value),
      };
      return <label className="issue-create-field" key={index}>
        <span>{label ?? t("work.body")}{!whole && mark(errors.find((error) => error.label?.trim() === label && error.field !== "code_validator"))}</span>
        {input?.kind === "dropdown" ? <select value={value} disabled={disabled} data-testid="issue-create-section" onChange={common.onChange}>
          {!input.options.includes(value) && <option value={value}>{value || t("work.chooseOne")}</option>}
          {input.options.map((option) => <option key={option}>{option}</option>)}
        </select>
          : input?.kind === "input" ? <input {...common} /> : <textarea {...common} rows={whole ? 14 : 3} />}
      </label>;
    })}
    {whole && strict && errors.some((error) => error.field !== "title") && <ul className="issue-create-warn" data-testid="issue-draft-errors">
      {errors.filter((error) => error.field !== "title").map((error, index) => <li key={index}>{validationErrorText(error)}</li>)}
    </ul>}
    {template.unsupportedInputs.length > 0 && <ul className="issue-create-warn" data-testid="issue-create-unsupported">
      {template.unsupportedInputs.map((each, index) => <li key={index}>{t("work.checkUnsupported", { label: each.label, reason: each.reason })}</li>)}
    </ul>}
    <div className="issue-create-mask">
      <select aria-label={t("work.hideSelection")} value="" disabled={disabled} data-testid="issue-create-mask"
        onChange={(event) => mask(event.target.value === "unknown" ? null : event.target.value as IssueSpanClass)}>
        <option value="" disabled hidden>{t("work.hideSelectionMenu")}</option>
        {(Object.keys(CLASS_LABEL) as IssueSpanClass[]).map((kind) => <option key={kind} value={kind}>{CLASS_LABEL[kind]} · {ACTION_LABEL[spanActions[kind]]}</option>)}
        <option value="unknown">{t("work.unknownClass", { action: ACTION_LABEL.user_confirm })}</option>
      </select>
      {spans.map((span, index) => {
        const action = span.class ? spanActions[span.class] : "user_confirm";
        const asks = action === "user_confirm" || needsDecision.includes(index) || span.decision !== null;
        const name = span.class ? CLASS_LABEL[span.class] : t("work.notSure");
        return <span className="issue-create-chip" key={`${span.field}-${span.start}`} data-testid="issue-draft-span">
          <span>{(span.field === "title" ? title : body).slice(span.start, span.end)}</span>
          <em>{asks ? name : `${name} · ${ACTION_LABEL[action]}`}</em>
          {asks && <select aria-label={t("work.handlingLabel")} value={span.decision ?? ""} disabled={disabled} data-testid="issue-draft-span-decision"
            className={needsDecision.includes(index) ? "issue-create-asks" : undefined}
            onChange={(event) => onSpans(spans.map((other, at) => at === index ? { ...other, decision: (event.target.value || null) as IssueDraftSpan["decision"] } : other))}>
            <option value="">{t("work.chooseHandlingOne")}</option>
            <option value="remove">{ACTION_LABEL.remove}</option>
            <option value="restorable_mask">{ACTION_LABEL.restorable_mask}</option>
          </select>}
          <button type="button" aria-label={t("work.unhide")} title={t("work.unhide")} disabled={disabled} onClick={() => onSpans(spans.filter((other) => other !== span))}><Icon name="close" size={11} /></button>
        </span>;
      })}
    </div>
    <p className="muted">{t("work.writingNotSaved")}</p>
  </>;
}
