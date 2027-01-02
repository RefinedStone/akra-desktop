import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Icon } from "../../src/renderer/design/icons";
import { advance, forget, stateAt, toggle, total, type Phase, type Project, type State } from "./core";
import "./settings.css";

type Action = { trigger: HTMLButtonElement } & (
  { kind: "forget"; project: Project } | { kind: "clear" } | { kind: "off" }
);

// 같은 페이지에서 설정을 다시 열면 적용한 값만 남는다. 띠에서 단계를 바꾸면 페이지가 새로 열린다.
let saved: { state: State; previous: Phase | null } | undefined;

export function useSettings(stage: string) {
  const [state, set] = useState(() => saved?.state ?? stateAt(stage));
  const [action, ask] = useState<Action | null>(null);
  const [draft, choose] = useState(() => state.locked);
  const [previous, save] = useState<Phase | null>(saved?.previous ?? null);
  const setup = state.phase === "setup";
  const locked = setup ? draft : state.locked;
  const count = total(state.projects);

  useEffect(() => {
    if (state.phase !== "setup") saved = { state, previous };
  }, [state, previous]);

  useEffect(() => {
    if (state.phase !== "reading" || action) return;
    const timer = setInterval(() => set(advance), 1200);
    return () => clearInterval(timer);
  }, [state.phase, action]);

  function change(projects: Project[]) {
    if (setup) choose(toggle(draft, projects));
    else set({ ...state, locked: toggle(locked, projects), notice: "" });
  }

  function confirm() {
    if (!action) return;
    if (action.kind === "forget") set(forget(state, action.project));
    if (action.kind === "clear") {
      set({ ...state, phase: "cleared", read: 0, failed: 0, notice: "검색용 사본을 지웠어요. 정한 내용은 남아 있어요." });
    }
    if (action.kind === "off") {
      save(state.phase);
      set({ ...state, phase: "off", notice: "" });
    }
    ask(null);
  }

  function start() {
    const phase = previous && previous !== "cleared" ? previous : "reading";
    set({ ...state, phase, locked: draft, notice: "" });
  }

  return { state, setup, locked, count, action, ask, confirm, change, start,
    begin: () => { choose(state.locked); set({ ...state, phase: "setup" }); },
    cancel: () => set({ ...state, phase: "off" }),
    returning: !!previous,
    pause: () => set({ ...state, phase: "paused" }),
    resume: () => set({ ...state, phase: "reading", notice: "" }),
  };
}
export type Settings = ReturnType<typeof useSettings>;

export const SOURCE = "Codex와 사용 중인 Claude Code의 대화를 읽고, 이 컴퓨터에만 검색용 사본을 저장해요.";
export const LOCK = "잠근 프로젝트도 읽어요. 다른 프로젝트에서 쓸 때마다 물어봐요. 외부에 조사를 맡길 때는 같은 프로젝트라도 보내기 전에 매번 물어봐요.";

// 잠금 해제나 잊기로 목록에서 사라질 행의 다음 단추를 찾는다. 마지막 행이면 앞 행을 쓴다.
export function neighbor(control: HTMLElement) {
  const row = control.closest("li");
  return (row?.nextElementSibling ?? row?.previousElementSibling)?.querySelector<HTMLElement>("input, button");
}

export function Screen({ data, children }: { data: Settings; children: ReactNode }) {
  const off = data.state.phase === "off";
  const content = useRef<HTMLDivElement>(null);
  const back = useRef<{ action: Action; adjacent?: HTMLElement | null } | null>(null);
  useLayoutEffect(() => {
    if (data.action) {
      back.current = { action: data.action, adjacent: neighbor(data.action.trigger) };
      return;
    }
    if (!back.current) return;
    const { action, adjacent } = back.current;
    back.current = null;
    if (action.trigger.isConnected && !action.trigger.disabled) action.trigger.focus();
    else if (adjacent?.isConnected) adjacent.focus();
    else {
      // 남은 행이 없으면 검색으로, 사본을 지우거나 끄면 새로 나타난 단추로 간다.
      const selector = action.kind === "forget" ? 'input[type="search"]' : "button:enabled";
      content.current?.querySelector<HTMLElement>(selector)?.focus();
    }
  }, [data.action]);
  return <div className="cs-root">
    <div className="cs-page">
      <div className="cs-heading"><h2>프로젝트 맥락</h2><span>{off || data.setup ? "꺼짐" : "켜짐"}</span></div>
      {data.action && <Confirm data={data} />}
      {/* 확인을 취소해도 찾던 이름과 목록의 스크롤 위치를 유지한다. */}
      <div ref={content} className="cs-content" hidden={!!data.action}>{off ? <Intro data={data} /> : children}</div>
    </div>
  </div>;
}

function Intro({ data }: { data: Settings }) {
  return <div className="cs-intro">
    <div className="cs-mark"><Icon name="message" size={28} /></div>
    <h2>지난 대화를 다음 일에 써요</h2>
    <p>{SOURCE}</p>
    <p>예전에 어떤 결정을 내렸는지 물으면, 그때 나눈 대화도 함께 보여 줘요.</p>
    <div className="cs-note"><Icon name="lock" />
      {data.returning ? "맥락을 껐어요. 저장한 내용과 잠금은 그대로예요. 잊은 대화는 다시 읽지 않아요." : "먼저 다른 프로젝트와 섞고 싶지 않은 일을 잠글 수 있어요."}
    </div>
    <button className="cs-primary" onClick={data.begin} data-testid="cs-begin">잠글 프로젝트 고르기 <Icon name="chevronRight" /></button>
  </div>;
}

export function SetupActions({ data }: { data: Settings }) {
  return <div className="cs-bar cs-bottom">
    <strong className="cs-grow">잠글 프로젝트 {data.locked.size}개</strong>
    <button className="cs-quiet" onClick={data.cancel}>취소</button>
    <button className="cs-primary" onClick={data.start} data-testid="cs-start">맥락 켜기</button>
  </div>;
}

export function Reading({ data }: { data: Settings }) {
  const { state: { phase, failed, read }, count } = data;
  const label = { off: "", setup: "", reading: "읽는 중", paused: "잠시 멈춤", done: "다 읽음", failed: "읽지 못한 대화가 있어요", cleared: "검색용 사본 없음" }[phase];
  return <section className="cs-progress" data-phase={phase} aria-label="대화 읽기">
    <div className="cs-bar">
      <div className="cs-grow">
        <strong className="cs-status" role="status">{label}</strong>
        <h3 data-testid="cs-count">대화 {count}개 중 {read}개 읽음</h3>
      </div>
      {phase === "reading" && <button onClick={data.pause} data-testid="cs-pause">잠시 멈추기</button>}
      {phase === "paused" && <button onClick={data.resume} data-testid="cs-resume">이어서 읽기</button>}
      {phase === "failed" && <button onClick={data.resume} data-testid="cs-retry">다시 시도</button>}
      {phase === "cleared" && <button onClick={data.resume} data-testid="cs-rebuild">다시 읽기</button>}
    </div>
    <progress max={count || 1} value={read} aria-label="읽은 대화 수" />
    {phase === "failed" && <p>대화 {failed}개를 열지 못했어요. 읽지 못한 대화만 다시 시도해요.</p>}
    {phase === "reading" && <p>{failed ? `읽지 못한 대화 ${failed}개를 다시 읽고 있어요.` : "최근 대화부터 읽어요. 읽은 대화는 지금도 찾을 수 있어요."}</p>}
    {phase === "paused" && <p>읽은 대화는 계속 찾을 수 있어요.</p>}
  </section>;
}

export function Controls({ data }: { data: Settings }) {
  return <div className="cs-bar cs-bottom">
    <button className="cs-quiet" disabled={!data.state.read} onClick={event => data.ask({ kind: "clear", trigger: event.currentTarget })} data-testid="cs-clear">
      <Icon name="trash" />검색용 사본 지우기
    </button>
    <button className="cs-quiet" onClick={event => data.ask({ kind: "off", trigger: event.currentTarget })} data-testid="cs-off">맥락 끄기</button>
  </div>;
}

// 설정 창 안에서 한 번 더 확인한다. ‘취소’에 먼저 초점을 두고 Esc도 취소로 처리한다.
function Confirm({ data }: { data: Settings }) {
  const cancel = useRef<HTMLButtonElement>(null);
  useEffect(() => { cancel.current?.focus(); }, []);
  const action = data.action!;
  const [title, remove, keep, button] = action.kind === "forget"
    ? [`‘${action.project.name}’ 프로젝트를 잊을까요?`,
      `이 프로젝트의 대화 ${action.project.talks}개에서 저장한 말과 검색용 사본, 정한 내용, 다른 일에 쓴 기록을 지워요. 되돌릴 수 없어요.`,
      "원본 대화와 파일은 그대로예요. 맥락을 다시 켜도 이 대화는 읽지 않아요.", "프로젝트 잊기"]
    : action.kind === "clear"
      ? ["검색용 사본을 지울까요?", `모든 프로젝트에서 읽은 대화 ${data.state.read}개의 검색용 사본만 지워요. 다시 읽기 전에는 이 대화를 검색할 수 없어요.`,
        "원본 대화, 정한 내용, 다른 일에 쓴 기록과 잠금은 그대로예요. 원본에서 다시 만들 수 있어요.", "사본만 지우기"]
      : ["맥락을 끌까요?", "이제 지난 대화를 읽거나 다른 일에 쓰지 않아요.",
        "저장한 내용과 잠금은 그대로예요. 나중에 다시 켤 수 있어요.", "맥락 끄기"];
  const dismiss = () => data.ask(null);
  return <section className="cs-intro cs-confirm" aria-labelledby="cs-question" onKeyDown={event => {
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); dismiss(); }
  }}>
    <div className="cs-mark"><Icon name={action.kind === "off" ? "message" : "trash"} size={24} /></div>
    <h2 id="cs-question">{title}</h2>
    <p>{remove}</p>
    <div className="cs-note"><Icon name="check" />{keep}</div>
    <div className="cs-bar">
      <button ref={cancel} onClick={dismiss}>취소</button>
      <button className={action.kind === "off" ? "cs-primary" : "cs-danger"} onClick={data.confirm} data-testid="cs-confirm">{button}</button>
    </div>
  </section>;
}

export function Notice({ data }: { data: Settings }) {
  return data.state.notice ? <p className="cs-notice" role="status"><Icon name="check" />{data.state.notice}</p> : null;
}
