// 승인 카드 안에 그리는 양식이다 (#2836): 추가 권한 내용, 도구의 사용자 입력, MCP elicitation.
// 응답은 그 요청의 응답 형식으로 만들어 `onRespond` 로 보낸다.
import { type FormEvent, type KeyboardEvent, useEffect, useId, useState } from "react";

import { t } from "../../shared/i18n";
import type { FileSystemPath } from "../../shared/protocol/generated/v2/FileSystemPath";
import type { RequestPermissionProfile } from "../../shared/protocol/generated/v2/RequestPermissionProfile";
import type { ToolRequestUserInputQuestion } from "../../shared/protocol/generated/v2/ToolRequestUserInputQuestion";
import { T } from "../design/T";
import { type ElicitationField, type ElicitationRequest, elicitationResponse, keptAnswers, userInputResponse } from "./approvals";
import { initialElicitationValue, validateElicitation } from "../../shared/elicitation";
import { useSettings } from "../session/settingsStore";
import { isSendKey } from "./composerKeys";
import { Markdown } from "./Markdown";

function permissionPath(path: FileSystemPath): string {
  if (path.type === "path") return path.path;
  if (path.type === "glob_pattern") return "glob: " + path.pattern;
  const special = path.value;
  const scope = special.kind === "unknown" ? special.kind + ": " + special.path : special.kind;
  return scope + ("subpath" in special && special.subpath !== null ? " / " + special.subpath : "");
}

const ACCESS_LABEL = { read: t("conversation.accessRead"), write: t("conversation.accessWrite"), deny: t("common.deny") } as const;

export function PermissionsDetail({ permissions }: { permissions: RequestPermissionProfile }) {
  const read = permissions.fileSystem?.read ?? [];
  const write = permissions.fileSystem?.write ?? [];
  return (
    <ul className="approval-permissions" data-testid="approval-permissions">
      {permissions.network?.enabled && <li>{t("conversation.useNetwork")}</li>}
      {read.map((path) => <li key={`r:${path}`}><T k="conversation.readPath" values={{ path: <code>{path}</code> }} /></li>)}
      {write.map((path) => <li key={`w:${path}`}><T k="conversation.writePath" values={{ path: <code>{path}</code> }} /></li>)}
      {permissions.fileSystem?.entries?.map((entry, index) => (
        <li key={index} data-testid="permission-entry">{ACCESS_LABEL[entry.access]} ({entry.access}): <code>{permissionPath(entry.path)}</code></li>
      ))}
      {permissions.fileSystem?.globScanMaxDepth !== undefined && (
        <li>{t("conversation.globDepth", { depth: permissions.fileSystem.globScanMaxDepth })}</li>
      )}
    </ul>
  );
}

const OTHER = "\u0000other";

type Answers<T> = Readonly<Record<string, T>>;

/** 화면을 떠났다 와도 쓰던 답이 남는다. 비밀 답은 두지 않는다. */
function useKeptAnswers<T>(requestKey: string, initial: Answers<T>, secrets: readonly string[] = []) {
  const [answers, setAnswers] = useState<Answers<T>>(() => ({ ...initial, ...keptAnswers.get(requestKey) as Answers<T> | undefined }));
  useEffect(() => {
    keptAnswers.set(requestKey, Object.fromEntries(Object.entries(answers).filter(([name]) => !secrets.includes(name))));
  }, [answers]); // 답이 바뀔 때만 둔다.
  return [answers, setAnswers, () => { keptAnswers.delete(requestKey); }] as const;
}

function QuestionInput({ question, value, onChange }: {
  question: ToolRequestUserInputQuestion;
  value: string;
  onChange(value: string): void;
}) {
  const options = question.options ?? [];
  const [other, setOther] = useState(options.length > 0 && !options.some((option) => option.label === value));
  const title = useId();
  const text = { className: "approval-text", "aria-label": question.question, value, "data-testid": "user-input-text",
    onKeyDown: (event: KeyboardEvent<HTMLInputElement | HTMLTextAreaElement>) => {
      const send = isSendKey(event, useSettings.getState().sendKey);
      // 한 줄 칸의 Enter 는 브라우저가 폼을 보낸다. 고른 키가 아니면 보내지 않는다.
      if (!send && !(question.isSecret && event.key === "Enter")) return;
      event.preventDefault();
      if (send) event.currentTarget.form?.requestSubmit();
    } };
  return (
    <div className="approval-question question-field" role={options.length > 0 ? "radiogroup" : "group"} aria-labelledby={title} data-testid="user-input-question">
      <div id={title}><Markdown text={question.question} images={false} /></div>
      {options.map((option) => (
        <label key={option.label} className="approval-option">
          <input type="radio" name={question.id} checked={!other && value === option.label}
            onChange={() => { setOther(false); onChange(option.label); }} />
          <span>{option.label}{option.description && <span className="muted"> — {option.description}</span>}</span>
        </label>
      ))}
      {question.isOther && options.length > 0 && (
        <label className="approval-option">
          <input type="radio" name={question.id} value={OTHER} checked={other} onChange={() => { setOther(true); onChange(""); }} />
          <span>{t("conversation.typeOwn")}</span>
        </label>
      )}
      {(options.length === 0 || other) && (question.isSecret
        ? <input type="password" {...text} onChange={(event) => onChange(event.target.value)} />
        : <textarea rows={1} {...text} onChange={(event) => onChange(event.target.value)} />)}
    </div>
  );
}

export function UserInputForm({ requestKey, questions, onRespond }: {
  requestKey: string;
  questions: ToolRequestUserInputQuestion[];
  onRespond(result: unknown): void;
}) {
  // 모델은 추천하는 답을 맨 앞에 둔다. 일을 멈추지 않는 질문의 카드와 같다.
  const [answers, setAnswers, forget] = useKeptAnswers<string>(requestKey, Object.fromEntries(questions.map(({ id, options }) => [id, options?.[0]?.label ?? ""])), questions.filter((question) => question.isSecret).map(({ id }) => id));
  const respond = (given: Answers<string>) => { forget(); onRespond(userInputResponse(given)); };
  const left = questions.filter(({ id }) => !answers[id]?.trim()).length;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (left < questions.length) respond(answers);
  };
  return (
    <form className="approval-form" onSubmit={submit} data-testid="user-input-form">
      {questions.map((question) => (
        <QuestionInput key={question.id} question={question} value={answers[question.id] ?? ""}
          onChange={(value) => setAnswers((current) => ({ ...current, [question.id]: value }))} />
      ))}
      <div className="approval-buttons">
        <button type="submit" className="button primary" disabled={left === questions.length} data-testid="user-input-submit">{t("conversation.sendAnswer")}</button>
        <button type="button" className="button" onClick={() => respond({})} data-testid="user-input-skip">{t("conversation.skipAnswer")}</button>
        {left > 0 && left < questions.length && <span className="muted">{t("conversation.sentWithoutAnswer", { count: left })}</span>}
      </div>
    </form>
  );
}

function FieldInput({ field, value, onChange }: { field: ElicitationField; value: unknown; onChange(value: unknown): void }) {
  if (field.input === "boolean") {
    return <input type="checkbox" checked={value === true} onChange={(event) => onChange(event.target.checked)} />;
  }
  if (field.input === "select") {
    const selected = value === undefined ? -1 : field.options.findIndex((option) => option.value === value);
    return (
      <select value={selected < 0 ? "" : String(selected)} aria-required={field.required}
        onChange={(event) => onChange(event.target.value === "" ? undefined : field.options[Number(event.target.value)]!.value)}>
        <option value="">{t("conversation.choose")}</option>
        {field.options.map((option, index) => <option key={option.value} value={String(index)}>{option.label || t("conversation.emptyText")}</option>)}
      </select>
    );
  }
  if (field.input === "multiSelect") {
    const selected = Array.isArray(value) ? value as string[] : [];
    return (
      <span className="approval-multi">
        {field.options.map((option) => (
          <label key={option.value}>
            <input type="checkbox" checked={selected.includes(option.value)}
              onChange={(event) => onChange(event.target.checked ? [...selected, option.value] : selected.filter((item) => item !== option.value))} />
            {option.label || t("conversation.emptyText")}
          </label>
        ))}
      </span>
    );
  }
  const numeric = field.input === "number" || field.input === "integer";
  const type = numeric ? "number" : field.format === "email" ? "email" : field.format === "uri" ? "url" : "text";
  return (
    <input type={type} step={field.input === "integer" ? 1 : "any"} aria-required={field.required}
      min={field.minimum} max={field.maximum}
      value={String(value ?? "")} onChange={(event) => onChange(event.target.value)} />
  );
}

function fieldHint(field: ElicitationField): string {
  return [
    field.minimum !== undefined ? t("conversation.minimum", { value: field.minimum }) : null,
    field.maximum !== undefined ? t("conversation.maximum", { value: field.maximum }) : null,
    field.minLength !== undefined ? t("conversation.minimumCharacters", { count: field.minLength }) : null,
    field.maxLength !== undefined ? t("conversation.maximumCharacters", { count: field.maxLength }) : null,
    field.minItems !== undefined ? t("conversation.minimumItems", { count: field.minItems }) : null,
    field.maxItems !== undefined ? t("conversation.maximumItems", { count: field.maxItems }) : null,
    field.format,
  ].filter(Boolean).join(" · ");
}

/** 스키마의 칸이다. MCP 서버의 폼과 모델의 묻기 카드(plan 36 §5.7)가 함께 쓴다. 카드의 겉모양은 각자 정한다. */
export function ElicitationFieldList({ fields, values, onChange }: {
  fields: readonly ElicitationField[]; values: Record<string, unknown>; onChange(name: string, value: unknown): void;
}) {
  return fields.map((field) => {
    const input = <FieldInput field={field} value={values[field.name]} onChange={(value) => onChange(field.name, value)} />;
    const detail = <>
      {field.description && <span className="muted">{field.description}</span>}
      {fieldHint(field) && <span className="muted">{fieldHint(field)}</span>}
    </>;
    return field.input === "multiSelect" ? (
      <fieldset key={field.name} className="approval-question approval-field">
        <legend>{field.label}{field.required ? " *" : ""}</legend>{input}{detail}
      </fieldset>
    ) : (
      <label key={field.name} className="approval-field">
        <span>{field.label}{field.required ? " *" : ""}</span>{input}{detail}
      </label>
    );
  });
}

export function ElicitationForm({ requestKey, request, onRespond: send }: { requestKey: string; request: ElicitationRequest; onRespond(result: unknown): void }) {
  const fields = request.fields;
  const [values, setValues, forget] = useKeptAnswers<unknown>(requestKey, Object.fromEntries((fields ?? []).map((field) => [field.name, initialElicitationValue(field)])));
  const onRespond = (result: unknown) => { forget(); send(result); };
  const [error, setError] = useState<string | null>(null);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (fields) {
      const result = validateElicitation(fields, values);
      if (result.error !== null) { setError(result.error); return; }
      onRespond(elicitationResponse("accept", result.content));
    } else if (request.url !== null) {
      onRespond(elicitationResponse("accept"));
    }
  };
  const canAccept = request.url !== null || fields !== null;
  return (
    <form className="approval-form" noValidate onSubmit={submit} data-testid="elicitation-form">
      <p className="approval-server"><T k="conversation.mcpServer" values={{ name: <code>{request.serverName}</code> }} /></p>
      <p>{request.message}</p>
      {request.url && (
        <p><T k="conversation.openAddress" values={{ address: /^https?:\/\//i.test(request.url)
          ? <a className="approval-url" href={request.url} target="_blank" rel="noreferrer" data-testid="elicitation-url">{request.url}</a>
          : <code className="approval-url" data-testid="elicitation-url">{request.url}</code> }} /></p>
      )}
      {fields && <ElicitationFieldList fields={fields} values={values} onChange={(name, value) => {
        setValues((current) => ({ ...current, [name]: value }));
        setError(null);
      }} />}
      {error && <p role="alert" data-testid="elicitation-error">{error}</p>}
      {!canAccept && <p data-testid="elicitation-unsupported">{t("conversation.formUnsupported")}</p>}
      <div className="approval-buttons">
        {canAccept && <button type="submit" className="button primary" data-testid="elicitation-accept">{request.url ? t("common.done") : t("common.send")}</button>}
        <button type="button" className="button" onClick={() => onRespond(elicitationResponse("decline"))} data-testid="elicitation-decline">{t("conversation.decline")}</button>
        <button type="button" className="button" onClick={() => onRespond(elicitationResponse("cancel"))} data-testid="elicitation-cancel">{t("common.cancel")}</button>
      </div>
    </form>
  );
}
