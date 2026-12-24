// plan 55 의 시안이 같이 쓰는 값 처리와 조각이다. 시안마다 배치만 다르다. 요청과 승인 값은 제품의 것과 같다: 승인은 화면에 보이는 공유본의
// 값이고, 글이 바뀌면 새 미리보기가 올 때까지 만들 수 없다.
import { type ReactElement, type ReactNode, type RefObject, useEffect, useRef, useState } from "react";
import { askConfirm } from "../../src/renderer/design/askConfirm";
import { Icon } from "../../src/renderer/design/icons";
import type { VariantProps } from "../../src/renderer/scenario/scenarioBridge";
import {
  creationNeedsConfirmation, ISSUE_CREATE_METHOD, type IssueCreationIntent, type IssueCreationOpened, type IssueCreationPreview, type IssueCreationPublished, type IssueCreationTarget,
} from "../../src/renderer/work/issueCreation";
import { addSpan, expectedLabels, type IssueDraftField, type IssueDraftSpan, type IssueDraftValidationError, type IssueSpanClass, shiftSpans, validationErrorText } from "../../src/renderer/work/issueDraft";
import type { GatewayRequest } from "../../src/renderer/work/notionHub";
import "./issue.css";

interface PanelProps { request: GatewayRequest; target: IssueCreationTarget; onClose(): void; openExternal(url: string): void }
const messageOf = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause));

export function useIssue({ stage, children }: VariantProps) {
  const { request, target, onClose, openExternal } = (children as ReactElement<PanelProps>).props;
  const [opened, setOpened] = useState<IssueCreationOpened | null>(null);
  const [text, setText] = useState({ title: "", body: "", spans: [] as IssueDraftSpan[] });
  const [labels, setLabels] = useState("");
  const [preview, setPreview] = useState<IssueCreationPreview | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [tried, setTried] = useState(stage !== "write");
  const intent = opened?.intent;
  const editable = intent?.state === "prepared";
  const dirty = editable && (text.title !== opened!.title || text.body !== opened!.body || text.spans.length > 0);

  /** 처음 연 빈 칸을 잘못이라고 하지 않는다. 쓰기 시작했거나 다음으로 가려고 한 뒤에 알린다. */
  const strict = tried || dirty;

  const install = (next: IssueCreationOpened) => { setOpened(next); setText({ title: next.title, body: next.body, spans: [] }); setPreview(null); };
  const installIntent = (next: IssueCreationIntent) => setOpened((current) => current && { ...current, intent: next });
  const perform = async <T,>(method: string, params: object, accept: (result: T) => void) => {
    setBusy(true); setMessage(null);
    try { accept(await request<T>(method, params)); } catch (cause) { setMessage(messageOf(cause)); } finally { setBusy(false); }
  };
  useEffect(() => { void perform<IssueCreationOpened>(ISSUE_CREATE_METHOD.open, target, install); }, [request, target]);
  useEffect(() => {
    setPreview(null);
    if (!intent || !editable) return;
    let current = true;
    const timer = window.setTimeout(() => void request<IssueCreationPreview>(ISSUE_CREATE_METHOD.preview, { target, intentId: intent.intentId, expectedLabels: expectedLabels(labels), text })
      .then((next) => { if (current) setPreview(next); }, (cause: unknown) => { if (current) setMessage(messageOf(cause)); }), 300);
    return () => { current = false; window.clearTimeout(timer); };
  }, [request, target, intent?.intentId, editable, text, labels]);

  const edit = (field: IssueDraftField, value: string) => { setMessage(null); setText((now) => ({ ...now, [field]: value, spans: shiftSpans(now.spans, field, now[field], value) })); };
  const mask = (field: IssueDraftField, start: number, end: number, spanClass: IssueSpanClass) => {
    const spans = addSpan(text.spans, { field, start, end, class: spanClass, decision: null });
    setMessage(spans ? null : "가릴 글을 먼저 선택하세요. 이미 가린 글과 겹치면 가릴 수 없습니다.");
    if (spans) setText({ ...text, spans });
  };
  const unmask = (span: IssueDraftSpan) => setText({ ...text, spans: text.spans.filter((each) => each !== span) });
  const shared = preview?.preview.status === "ready" ? preview.preview : null;
  const approval = shared?.publishable ? preview!.approval : null;
  const publish = () => approval && perform<IssueCreationPublished>(ISSUE_CREATE_METHOD.publish, { target, intentId: intent!.intentId, text, approval, sharedCopyOnly: false }, (result) => {
    if (result.status === "blocked") setPreview(result.preview);
    else if (result.status === "refused") setMessage("만들지 않았습니다. 공유본을 다시 확인하세요.");
    else installIntent(result.intent);
  });
  const recheck = () => perform<IssueCreationIntent>(ISSUE_CREATE_METHOD.recheck, { target, intentId: intent!.intentId }, installIntent);
  const confirm = (url: string) => perform<IssueCreationIntent>(ISSUE_CREATE_METHOD.confirm, { target, intentId: intent!.intentId, url }, installIntent);
  const restart = (acknowledgeUncertain: boolean) => perform<IssueCreationOpened>(ISSUE_CREATE_METHOD.restart, { target, previousIntentId: intent!.intentId, acknowledgeUncertain }, (next) => { install(next); setTried(false); });
  /** 원문은 이 화면에만 있다. 그래서 닫기 전에 묻는다. */
  const close = async () => { if (!dirty || await askConfirm("쓰던 이슈는 저장되지 않습니다. 닫을까요?", "닫기")) onClose(); };
  return { name: `${target.owner}/${target.repository}`, opened, intent, editable, text, edit, mask, unmask, labels, setLabels, shared, approval, publish, recheck, confirm, restart, close, openExternal, busy, message, strict, setTried };
}
export type Issue = ReturnType<typeof useIssue>;

export interface Section { label: string; start: number; end: number }
/** 본문에서 요구된 `## 제목` 의 글 범위이다. 하나라도 없으면 null 이고, 그때는 본문을 한 칸으로 고친다. */
export function sectionsOf(opened: IssueCreationOpened, body: string): Section[] | null {
  const labels = [...opened.template.requiredInputs.map((each) => each.label), ...opened.requiredSections];
  const heads = labels.map((label) => { const head = `## ${label}\n`; const at = body.indexOf(head); return { label, at, start: at + head.length }; });
  if (heads.length === 0 || heads.some((head, index) => head.at < 0 || (index === 0 ? head.at > 0 : head.at < heads[index - 1]!.at))) return null;
  return heads.map((head, index) => ({ label: head.label, start: head.start, end: heads[index + 1]?.at ?? body.length }));
}

const CLASS: Record<IssueSpanClass, string> = { secret: "비밀값", name: "이름", path: "경로", log: "로그" };
const ACTION = { remove: "지움", restorable_mask: "표식으로 바꿈", user_confirm: "직접 정함" };

export interface Area { input: RefObject<HTMLInputElement | HTMLTextAreaElement | null>; field: IssueDraftField; offset: number }
/** 마지막으로 글을 고른 칸이다. 가리기는 그 칸의 선택을 쓴다. */
export function useArea() {
  const area = useRef<Area | null>(null);
  return { area, focus: (next: Area) => () => { area.current = next; } };
}

export function MaskTools({ issue, area }: { issue: Issue; area: RefObject<Area | null> }) {
  const { opened, text, mask, unmask } = issue;
  return <div className="ni-mask">
    <select aria-label="선택한 글 가리기" value="" data-testid="ni-mask" onChange={(event) => {
      const at = area.current, input = at?.input.current;
      const kind = event.target.value as IssueSpanClass;
      mask(at?.field ?? "body", (input?.selectionStart ?? 0) + (at?.offset ?? 0), (input?.selectionEnd ?? 0) + (at?.offset ?? 0), kind);
    }}>
      <option value="" disabled hidden>선택한 글 가리기…</option>
      {(Object.keys(CLASS) as IssueSpanClass[]).map((kind) => <option key={kind} value={kind}>{CLASS[kind]} · {ACTION[opened!.spanActions[kind]]}</option>)}
    </select>
    {text.spans.map((span) => <span className="ni-chip" key={`${span.field}-${span.start}`} data-testid="ni-span">
      <span>{text[span.field].slice(span.start, span.end)}</span><em>{span.class && `${CLASS[span.class]} · ${ACTION[opened!.spanActions[span.class]]}`}</em>
      <button type="button" aria-label="가리기 취소" title="가리기 취소" onClick={() => unmask(span)}><Icon name="close" size={11} /></button>
    </span>)}
  </div>;
}

const Mark = ({ issue, error }: { issue: Issue; error?: string }) => error ? (issue.strict ? <b>{error}</b> : <i>필수</i>) : null;

export function TitleField({ issue, focus, error }: { issue: Issue; focus: ReturnType<typeof useArea>["focus"]; error?: string }) {
  const input = useRef<HTMLInputElement>(null);
  return <label className="ni-field"><span>제목<Mark issue={issue} error={error} /></span>
    <input ref={input} value={issue.text.title} disabled={issue.busy} onFocus={focus({ input, field: "title", offset: 0 })} onChange={(event) => issue.edit("title", event.target.value)} data-testid="ni-title" /></label>;
}

export function BodyField({ issue, focus, section, error, input: given }: { issue: Issue; focus: ReturnType<typeof useArea>["focus"]; section?: Section; error?: string; input?: RefObject<HTMLTextAreaElement | null> }) {
  const own = useRef<HTMLTextAreaElement>(null);
  const input = given ?? own;
  const { body } = issue.text;
  const { start, end } = section ?? { start: 0, end: body.length };
  // 섹션 뒤의 빈 줄은 보이지 않게 두고, 고칠 때 그대로 돌려놓는다.
  const raw = body.slice(start, end);
  const tail = section ? (end === body.length ? "\n" : "\n\n") : "";
  const value = raw.slice(0, raw.length - Math.min(raw.length - raw.replace(/\n+$/, "").length, tail.length));
  return <label className="ni-field"><span>{section?.label ?? "본문"}<Mark issue={issue} error={error} /></span>
    <textarea ref={input} rows={section ? 3 : 14} value={value} disabled={issue.busy} data-testid={section ? "ni-section" : "ni-body"} onFocus={focus({ input, field: "body", offset: start })}
      onChange={(event) => issue.edit("body", body.slice(0, start) + event.target.value + tail + body.slice(end))} /></label>;
}

export const errorOf = (errors: readonly IssueDraftValidationError[] | undefined, label: string | null) => {
  const found = errors?.find((each) => each.label === label && (label !== null || each.field === "title"));
  return found && (found.kind === "empty" ? "비어 있음" : found.kind === "missing" ? "없음" : "형식이 다름");
};

/** 고칠 것 목록이다. 누르면 그 자리로 간다. */
export function Problems({ issue, go }: { issue: Issue; go(label: string | null): void }) {
  const errors = issue.shared?.errors ?? [];
  if (errors.length === 0 || !issue.strict) return null;
  return <ul className="ni-problems" data-testid="ni-problems">{errors.map((error, index) => <li key={index}>
    <button type="button" onClick={() => go(error.label)}><Icon name="alert" size={13} />{validationErrorText(error)}</button>
  </li>)}</ul>;
}

export function SharedCopy({ issue }: { issue: Issue }) {
  const copy = issue.shared?.sharedCopy;
  if (!copy) return <p className="muted">공유본을 만드는 중…</p>;
  return <article className="ni-copy" data-testid="ni-copy"><h3>{copy.title || "제목 없음"}</h3><pre>{copy.body}</pre></article>;
}

/** 이슈를 만든 뒤에 Akra 가 어떻게 할지의 예상이다. 한 줄로 답하고, 나머지는 펼친다. */
export function Automation({ issue }: { issue: Issue }) {
  const readiness = issue.shared?.readiness;
  const found = readiness?.status === "assessed" ? readiness.assessment : null;
  return <details className="ni-auto" data-testid="ni-auto">
    <summary><Icon name="bolt" size={13} />만든 뒤 자동화: {found ? found.modeSummary : readiness?.status === "cannot_assess" ? readiness.summary : "검사하는 중…"}</summary>
    <label className="ni-field"><span>붙일 라벨로 다시 예상하기</span><input value={issue.labels} placeholder="예: akra:auto, docs" onChange={(event) => issue.setLabels(event.target.value)} data-testid="ni-labels" /></label>
    {found && <><p>예상 위험: {found.riskSummary}</p><ul>{found.expectedGates.map((gate) => <li key={gate.gate}>{gate.summary}: {gate.actionSummary}</li>)}</ul></>}
    <p className="muted">예상일 뿐입니다. 라벨을 붙이거나 실행을 허가하지 않습니다.</p>
  </details>;
}

/** 만든 뒤, 또는 만든 결과를 모를 때의 화면이다. */
export function Outcome({ issue }: { issue: Issue }) {
  const { intent, busy, name } = issue;
  const [url, setUrl] = useState("");
  const [known, setKnown] = useState(false);
  if (!intent) return null;
  if (creationNeedsConfirmation(intent)) return <div className="ni-outcome" data-testid="ni-unsure">
    <h3><Icon name="alert" size={15} />이슈가 만들어졌는지 모릅니다</h3>
    <p>답을 받기 전에 연결이 끊겼습니다. 두 번 만들지 않으려고 다시 보내지 않았습니다.</p>
    <button type="button" className="button primary" disabled={busy} onClick={() => void issue.recheck()} data-testid="ni-recheck">GitHub 에서 확인</button>
    <details><summary>직접 찾았거나 새로 시작하려면</summary>
      <label className="ni-field"><span>만들어진 이슈의 주소</span><input value={url} placeholder={`https://github.com/${name}/issues/번호`} onChange={(event) => setUrl(event.target.value)} data-testid="ni-url" /></label>
      <button type="button" className="button" disabled={busy || !url.trim()} onClick={() => void issue.confirm(url.trim())} data-testid="ni-confirm">이 이슈가 맞음</button>
      <label className="ni-check"><input type="checkbox" checked={known} onChange={(event) => setKnown(event.target.checked)} data-testid="ni-ack" />이슈가 두 개가 될 수 있음을 압니다.</label>
      <button type="button" className="button" disabled={busy || !known} onClick={() => void issue.restart(true)} data-testid="ni-restart">새 이슈로 다시 쓰기</button>
    </details>
    {intent.sharedCopy && <details><summary>보낸 내용</summary><article className="ni-copy"><h3>{intent.sharedCopy.title}</h3><pre>{intent.sharedCopy.body}</pre></article></details>}
  </div>;
  return <div className="ni-outcome" data-testid="ni-done">
    <h3><Icon name="check" size={15} />이슈 #{intent.created?.locator.number} 를 만들었습니다</h3>
    <p>{intent.sharedCopy?.title}</p>
    <div className="ni-row">
      <button type="button" className="button primary" onClick={() => issue.openExternal(intent.created!.url)} data-testid="ni-open">GitHub 에서 열기</button>
      <button type="button" className="button" disabled={busy} onClick={() => void issue.restart(false)} data-testid="ni-another">하나 더 만들기</button>
    </div>
  </div>;
}

export function Head({ issue, children }: { issue: Issue; children?: ReactNode }) {
  return <header className="ni-head"><h2>새 이슈 <span className="muted">{issue.name}</span></h2>{children}
    <button type="button" className="icon-button" aria-label="닫기" onClick={() => void issue.close()} data-testid="ni-close"><Icon name="close" size={15} /></button></header>;
}

export function Bar({ issue, children }: { issue: Issue; children: ReactNode }) {
  const errors = issue.shared?.errors.length ?? 0;
  const status = issue.message ?? (!issue.shared ? "검사하는 중…" : errors > 0 ? (issue.strict ? `고칠 것 ${errors}개` : `필수 ${errors}칸을 채우세요`) : "만들 수 있습니다. 아직 보내지 않았습니다.");
  return <footer className="ni-bar" data-testid="ni-bar"><span role="status" className={issue.message || (errors > 0 && issue.strict) ? "ni-warn" : "muted"}>{status}</span>{children}</footer>;
}
export const Publish = ({ issue }: { issue: Issue }) => <button type="button" className="button primary" disabled={!issue.approval || issue.busy} onClick={() => void issue.publish()} data-testid="ni-publish">
  {issue.busy ? "만드는 중…" : "이 내용으로 이슈 만들기"}</button>;
