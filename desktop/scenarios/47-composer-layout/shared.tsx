// 시안들이 같이 쓰는 부품이다: 입력창의 상태, 뜨는 창, 자료 붙이기, 권한 확인, 진행 중 줄. 시안의 배치는 variants/ 에 있다.
// 시나리오는 아무것도 보내지 않는다. 보내면 `busy` 단계로 간다.
import { useState, type ReactNode } from "react";

import { Icon } from "../../src/renderer/design/icons";
import type { VariantProps } from "../../src/renderer/scenario/scenarioBridge";
import { APPROVALS, composerAt, CONTEXT_PERCENT, CURRENT, DOCS, SANDBOXES, type Choice, type ComposerState, type TurnSettings } from "./core";
import "./composer.css";

export type Change = (next: Partial<ComposerState>) => void;

const wider = (choices: readonly Choice[], next: string, now: string) =>
  choices.findIndex((each) => each.value === next) > choices.findIndex((each) => each.value === now);

export function useComposer(stage: string) {
  const [state, setState] = useState(composerAt(stage));
  const [confirmed, setConfirmed] = useState(false);
  const change: Change = (next) => setState((now) => ({ ...now, ...next }));
  const set = (next: Partial<TurnSettings>) => {
    setConfirmed(false);
    setState((now) => ({ ...now, settings: { ...now.settings, ...next } }));
  };
  const { settings } = state;
  const needsConsent = !confirmed && (wider(APPROVALS, settings.approval, CURRENT.approval) || wider(SANDBOXES, settings.sandbox, CURRENT.sandbox));
  const pending = (Object.keys(CURRENT) as (keyof TurnSettings)[]).some((key) => settings[key] !== CURRENT[key]);
  return { state, change, set, pending, needsConsent, confirm: () => setConfirmed(true), reset: () => set(CURRENT) };
}
export type ComposerModel = ReturnType<typeof useComposer>;

/** 누르면 창이 뜨는 단추이다. 밖을 누르면 닫힌다. */
export function Pop({ label, title, testId, end, startOpen = false, className = "chip-button", children }: {
  label: ReactNode; title: string; testId: string; end?: boolean; startOpen?: boolean; className?: string;
  children: ReactNode | ((close: () => void) => ReactNode);
}) {
  const [open, setOpen] = useState(startOpen);
  const close = () => setOpen(false);
  return (
    <span className="picker">
      <button type="button" className={className} title={title} aria-label={title} aria-expanded={open} data-testid={testId} onClick={() => setOpen(!open)}>{label}</button>
      {open && <>
        <div className="backdrop" onClick={close} />
        <div className={end ? "c47-pop end" : "c47-pop"} data-testid={`${testId}-pop`}>{typeof children === "function" ? children(close) : children}</div>
      </>}
    </span>
  );
}

export function Options({ choices, value, current, onPick }: { choices: readonly Choice[]; value: string; current: string; onPick(value: string): void }) {
  return <>{choices.map((choice) => (
    <button key={choice.value} type="button" className="c47-row" role="option" aria-selected={choice.value === value} onClick={() => onPick(choice.value)}>
      <span className="menu-check">{choice.value === value && <Icon name="check" size={12} />}</span>
      {choice.value}
      <span className="c47-hint">{choice.hint}{choice.value === current && " · 지금"}</span>
    </button>
  ))}</>;
}

/** "+" 이다: 파일·행, 이미지, 관련 문서를 한곳에서 붙인다. */
export function AddMenu({ state, change }: { state: ComposerState; change: Change }) {
  const [view, setView] = useState<"list" | "file" | "docs">("list");
  return (
    <Pop label={<Icon name="plus" />} title="자료 붙이기" testId="c47-add" className="icon-button">
      {(close) => {
        const done = (next: Partial<ComposerState>) => {
          change(next);
          setView("list");
          close();
        };
        if (view === "file") return (
          <form className="c47-form" onSubmit={(event) => {
            event.preventDefault();
            const form = new FormData(event.currentTarget);
            done({ files: [...state.files, `${form.get("path")}:${form.get("start")}–${form.get("end")}`] });
          }}>
            <label>저장소 상대 경로<input name="path" defaultValue="cart.ts" autoFocus /></label>
            <div className="c47-form-lines">
              <label>시작 줄<input name="start" type="number" min="1" defaultValue="6" /></label>
              <label>끝 줄<input name="end" type="number" min="1" defaultValue="12" /></label>
            </div>
            <button type="submit" className="button primary">붙이기</button>
          </form>
        );
        if (view === "docs") return <>
          <h4>이 저장소에서 찾은 문서</h4>
          {DOCS.map((doc) => <p key={doc}>{doc}</p>)}
          <div className="c47-form"><button type="button" className="button primary" onClick={() => done({ docs: DOCS })}>다음 턴에 같이 보내기</button></div>
        </>;
        return <>
          <button type="button" className="c47-row" onClick={() => setView("file")}><Icon name="file" size={14} />파일과 줄<span className="c47-hint">최대 8개</span></button>
          <button type="button" className="c47-row" onClick={() => done({ files: [...state.files, "screenshot.png"] })}><Icon name="paperclip" size={14} />이미지<span className="c47-hint">붙여넣기도 됨</span></button>
          <button type="button" className="c47-row" onClick={() => setView("docs")}><Icon name="book" size={14} />관련 문서<span className="c47-hint">이슈, 문서</span></button>
        </>;
      }}
    </Pop>
  );
}

export function Chips({ state, change }: { state: ComposerState; change: Change }) {
  if (state.files.length + state.docs.length === 0) return null;
  const chip = (key: string, text: string, remove: () => void) => (
    <span key={key} className="chip">{text}
      <button type="button" className="chip-close" title={`${text} 빼기`} aria-label={`${text} 빼기`} onClick={remove}><Icon name="close" size={11} /></button>
    </span>
  );
  return (
    <div className="c47-chips" data-testid="c47-chips">
      {state.files.map((file, at) => chip(`${at}:${file}`, file, () => change({ files: state.files.filter((_, index) => index !== at) })))}
      {state.docs.length > 0 && chip("docs", `관련 문서 ${state.docs.length}`, () => change({ docs: [] }))}
    </div>
  );
}

/** 문맥 사용량과 압축이다. 지금은 입력창 위의 한 줄이다. */
export function ContextInfo() {
  const [asked, setAsked] = useState(false);
  return <>
    <h4>문맥 {CONTEXT_PERCENT}% 사용 · 76,000 / 200,000</h4>
    <p>압축하면 엔진이 앞 대화를 줄입니다. 모델 사용량이 생길 수 있습니다.</p>
    <div className="c47-form"><button type="button" className="button" data-testid="c47-compact" disabled={asked} onClick={() => setAsked(true)}>{asked ? "압축을 요청했습니다 (시나리오)" : "문맥 압축"}</button></div>
  </>;
}

export function Ring() {
  const length = 2 * Math.PI * 7;
  return <>
    <svg width="16" height="16" viewBox="0 0 18 18" aria-hidden>
      <circle cx="9" cy="9" r="7" fill="none" stroke="var(--line-strong)" strokeWidth="2" />
      <circle cx="9" cy="9" r="7" fill="none" stroke="var(--accent)" strokeWidth="2" strokeDasharray={length} strokeDashoffset={length * (1 - CONTEXT_PERCENT / 100)} transform="rotate(-90 9 9)" />
    </svg>
    {CONTEXT_PERCENT}%
  </>;
}

/** 지금 제품의 설정 줄에 있는 두 단추이다: 목록 새로 고침, 지금 설정으로 되돌리기. */
export function SettingsActions({ model }: { model: ComposerModel }) {
  const [asked, setAsked] = useState(false);
  return (
    <div className="c47-actions">
      <button type="button" className="subtle-button" disabled={!model.pending} onClick={model.reset}>지금 설정으로 되돌리기</button>
      <button type="button" className="subtle-button" disabled={asked} onClick={() => setAsked(true)}>{asked ? "새로 고쳤습니다 (시나리오)" : "목록 새로 고침"}</button>
    </div>
  );
}

/** 넓은 권한은 사람이 한 번 더 누른 뒤에 보낸다. 지금 제품의 규칙과 같다. */
export function Consent({ model }: { model: ComposerModel }) {
  if (!model.needsConsent) return null;
  const { approval, sandbox } = model.state.settings;
  return (
    <div className="c47-consent" role="alert" data-testid="c47-consent">
      <span>권한이 넓어집니다: <strong>{sandbox}</strong> · {approval}. 다음 턴부터 계속 적용됩니다.</span>
      <button type="button" className="button" onClick={model.reset}>되돌리기</button>
      <button type="button" className="button primary" onClick={model.confirm}>넓은 권한 허용</button>
    </div>
  );
}

/** 입력창의 틀이다. 시안은 막대에 놓을 것과 입력창 아래에 놓을 것만 준다. */
export function Frame({ model, goTo, left, right, below }: {
  model: ComposerModel; goTo: VariantProps["goTo"]; left: ReactNode; right?: ReactNode; below?: ReactNode;
}) {
  const { state, change, needsConsent } = model;
  const empty = !state.draft.trim() && state.files.length === 0;
  const blocked = empty || needsConsent;
  // 진행 중에는 두 길이 있다. 지금 제품과 같다: 바로 지시(steer)와 끝나면 보내기(대기열).
  const send = () => (state.running ? change({ draft: "" }) : goTo?.("busy"));
  const queue = () => change({ queued: [...state.queued, state.draft], draft: "" });
  return (
    <div className="composer-area" data-testid="c47-composer">
      <div className="column">
        {state.queued.length > 0 && (
          <ul className="queued" data-testid="c47-queue">
            {state.queued.map((text, at) => (
              <li key={`${at}:${text}`}><Icon name="clock" size={13} /><span className="queued-text">{text}</span>
                <button type="button" className="icon-button" title="대기 메시지 삭제" aria-label="대기 메시지 삭제" onClick={() => change({ queued: state.queued.filter((_, index) => index !== at) })}><Icon name="close" size={13} /></button>
              </li>
            ))}
          </ul>
        )}
        <div className="composer">
          <Consent model={model} />
          <Chips state={state} change={change} />
          <textarea data-testid="composer-input" rows={1} value={state.draft} onChange={(event) => change({ draft: event.target.value })}
            placeholder={state.running ? "진행 중인 작업에 추가할 내용을 입력하세요" : "무엇을 할까요?  @ 파일 · / 명령"} />
          <div className="composer-bar">
            <AddMenu state={state} change={change} />
            {left}
            <span className="bar-spacer" />
            {right}
            {state.running && <button type="button" className="round-button stop" title="중단" aria-label="중단" onClick={() => goTo?.("write")}><span className="stop-square" /></button>}
            {state.running && <button type="button" className="subtle-button" data-testid="c47-queue-send" disabled={blocked} onClick={queue}>끝나면 보내기</button>}
            <button type="button" className="round-button send" data-testid="c47-send" disabled={blocked} title={needsConsent ? "먼저 권한을 확인하세요" : undefined} onClick={send}>
              {state.running ? "지금 지시" : "보내기"}<Icon name="arrowUp" />
            </button>
          </div>
        </div>
        {below}
      </div>
    </div>
  );
}

/** 지금 화면이다. 비교용이고 고르는 시안이 아니다. */
export function Today({ children }: VariantProps) {
  return <>{children}</>;
}
