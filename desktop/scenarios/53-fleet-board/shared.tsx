// 시안들이 같이 쓰는 부품이다: 할 일의 순서, 한 줄, 단추, "⋯" 메뉴, 진행 중인 대화. 단추는 이 시나리오 안에서 줄을 없애거나 옮긴다.
import { Fragment, useSyncExternalStore, type ReactNode } from "react";

import { Icon } from "../../src/renderer/design/icons";
import { MenuItem, PopMenu } from "../../src/renderer/design/PopMenu";
import { attentionCauseText } from "../../src/renderer/kernel/attentionWords";
import { toast, useUiStore } from "../../src/renderer/session/uiStore";
import { folderName, relativeAge } from "../../src/renderer/sidebar/threadStatus";
import type { AttentionCause } from "../../src/shared/kernel-protocol/generated";
import { demandsAt, followsAt, REPOS, silentAt, type Demand, type Follow } from "./core";
import "./fleet.css";

/** 순서의 규칙이다. 답이 없으면 일이 멈춰 있는 것이 먼저이고, 급하지 않은 제안이 마지막이다. */
export const GROUPS = [
  { id: "stopped", title: "답을 기다리는 일", hint: "답할 때까지 멈춰 있습니다." },
  { id: "check", title: "확인할 결과", hint: "실패했거나 끝을 확인하지 못했습니다." },
  { id: "offer", title: "제안", hint: "급하지 않습니다." },
] as const;
type GroupId = (typeof GROUPS)[number]["id"];
const GROUP: Record<AttentionCause, GroupId> = {
  approval_pending: "stopped", issue_decision_pending: "stopped", task_awaiting_user: "stopped", auto_follow_paused: "stopped",
  turn_failed: "check", turn_interrupted: "check", turn_lost: "check", pr_validation_blocked: "check", pr_validation_failed: "check",
  criteria_not_met: "check", evidence_stale: "check", planning_invalid: "check",
  task_proposed: "offer", pr_creation_offered: "offer",
};
export const groupOf = (demand: Demand): GroupId => GROUP[demand.item.cause];

// 눌러 본 결과이다. 페이지를 다시 열면 처음으로 돌아간다.
interface Marks { done: ReadonlySet<string>; later: ReadonlySet<string>; pinned: ReadonlySet<string>; seen: boolean }
let marks: Marks = { done: new Set(), later: new Set(), pinned: new Set(), seen: false };
const listeners = new Set<() => void>();
const change = (next: Partial<Marks>) => { marks = { ...marks, ...next }; listeners.forEach((each) => each()); };
const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };
const toggled = (set: ReadonlySet<string>, key: string) => { const next = new Set(set); if (!next.delete(key)) next.add(key); return next; };
export const keyOf = (demand: Demand) => `${demand.repo} ${demand.item.id}`;

export function useBoard(stage: string) {
  const { done, later, pinned } = useSyncExternalStore(subscribe, () => marks);
  const left = demandsAt(stage).filter((each) => !done.has(keyOf(each)));
  const order = (each: Demand) => (pinned.has(keyOf(each)) ? -1 : GROUPS.findIndex((group) => group.id === groupOf(each)));
  const demands = left.filter((each) => !later.has(keyOf(each))).sort((a, b) => order(a) - order(b));
  return { demands, later: left.filter((each) => later.has(keyOf(each))), pinned, follows: followsAt(stage), silent: silentAt(stage) };
}
export type Board = ReturnType<typeof useBoard>;

/** 시안은 현황판을 볼 때만 바꾼다. 다른 보기에서는 제품의 화면이다. */
export function OnFleet({ children, board }: { children?: ReactNode; board: ReactNode }) {
  return useUiStore((state) => state.view) === "fleet" ? <div className="c53" data-testid="c53">{board}</div> : <>{children}</>;
}

const OPEN: Record<Demand["item"]["subject"]["kind"], string> = {
  thread: "대화 열기", task: "작업 열기", pull_request: "PR 확인 열기", issue_decision: "이슈 열기", repository: "계획 열기",
};
export const openDemand = (demand: Demand) => toast(`시안입니다. 제품에서는 "${demand.item.summary}" 의 ${OPEN[demand.item.subject.kind].replace(" 열기", "")} 화면을 엽니다.`);
export const openRepo = (repo: string) => toast(`시안입니다. 제품에서는 ${folderName(repo)} 의 커널에 연결하고 할 일을 다시 읽습니다.`);
const finish = (demand: Demand, what: string) => { change({ done: toggled(marks.done, keyOf(demand)) }); toast(`${what}: ${demand.item.summary}`); };

/** 첫 단추가 그 일의 대표 동작이다. 여기서 끝낼 수 없는 일은 해당 화면을 연다. */
export function Actions({ demand }: { demand: Demand }) {
  const button = (label: string, run: () => void, primary = false) =>
    <button type="button" className={primary ? "button primary" : "button"} onClick={run}>{label}</button>;
  if (demand.item.cause === "approval_pending") {
    return <>{button("허용", () => finish(demand, "허용했습니다"), true)}{button("거부", () => finish(demand, "거부했습니다"))}</>;
  }
  if (demand.item.cause === "pr_creation_offered") {
    return <>{button("등록", () => finish(demand, "등록했습니다"))}{button("이번만 무시", () => finish(demand, "무시했습니다"))}</>;
  }
  return button(OPEN[demand.item.subject.kind], () => openDemand(demand));
}

export function RowMenu({ demand, board }: { demand: Demand; board: Board }) {
  const key = keyOf(demand);
  return <PopMenu name={`${demand.item.summary}, 다른 동작`} icon="more" testId="c53-menu">{(close) => {
    const item = (label: string, run: () => void, on?: boolean) => <MenuItem on={on} onClick={() => { close(); run(); }}>{label}</MenuItem>;
    return <>
      {item(OPEN[demand.item.subject.kind], () => openDemand(demand))}
      {demand.failure && item("실패 기록 넘기기", () => toast(`시안입니다. 제품에서는 "${demand.item.summary}" 의 실패 기록을 입력창에 넣습니다.`))}
      {item("맨 위에 고정", () => change({ pinned: toggled(marks.pinned, key) }), board.pinned.has(key))}
      {item("1시간 미루기", () => change({ later: toggled(marks.later, key) }))}
      <p className="muted c53-note">고정과 미루기는 이 PC 의 표시만 바꿉니다. 답을 보내지 않습니다.</p>
    </>;
  }}</PopMenu>;
}

/** 저장소 이름과 시각이다. 커널이 시각을 주지 않으면 적지 않는다. */
export function Where({ demand, repo = true, after }: { demand: Demand; repo?: boolean; after?: boolean }) {
  const at = demand.item.updated_at;
  const parts = [repo && folderName(demand.repo), at && `${relativeAge(Date.parse(at) / 1000, Date.now())} 전`].filter(Boolean);
  return parts.length > 0 ? <span className="c53-where" title={demand.repo}>{after && "· "}{parts.join(" · ")}</span> : null;
}

/** 할 일 한 줄이다. 승인은 명령을 읽지 않고 누르지 않도록 명령을 같이 보인다. */
export function DemandRow({ demand, board, repo }: { demand: Demand; board: Board; repo?: boolean }) {
  return <li className="c53-row" data-testid="c53-row" data-group={groupOf(demand)}>
    <span className="c53-mark" aria-hidden />
    <div className="c53-text">
      <button type="button" className="c53-title" onClick={() => openDemand(demand)}>{demand.item.summary}</button>
      <p>{board.pinned.has(keyOf(demand)) && "고정 · "}{attentionCauseText(demand.item.cause)} <Where demand={demand} repo={repo} after /></p>
      {demand.command && <><code>$ {demand.command.text}</code><p className="muted">{demand.command.reason}</p></>}
      {demand.failure && <Failure failure={demand.failure} />}
    </div>
    <div className="c53-actions"><Actions demand={demand} /><RowMenu demand={demand} board={board} /></div>
  </li>;
}

export function Failure({ failure, open }: { failure: NonNullable<Demand["failure"]>; open?: boolean }) {
  return <details className="c53-failure" open={open}><summary>실패한 까닭 보기</summary><p>{failure.error}</p><p>{failure.answer}</p></details>;
}

export function Silent({ board }: { board: Board }) {
  return <>{board.silent.map((repo) => <p key={repo} className="c53-silent" role="status" data-testid="c53-silent">
    <Icon name="alert" size={14} /><span>{folderName(repo)} 의 할 일은 모릅니다. 커널이 꺼져 있습니다.</span>
    <button type="button" className="button" onClick={() => openRepo(repo)}>연결하기</button>
  </p>)}</>;
}

export function Head({ board, children }: { board: Board; children?: ReactNode }) {
  const count = board.demands.length, known = REPOS.length - board.silent.length;
  return <header className="c53-head">
    <h1>현황판</h1>
    <span>{count > 0 ? <strong>할 일 {count}개</strong> : <strong>지금 할 일이 없습니다</strong>} <span className="muted">· 저장소 {known}개를 확인했습니다</span></span>
    <span className="bar-spacer" />
    {children}
    <button type="button" className="icon-button" title="다시 읽기" aria-label="다시 읽기" onClick={() => toast("할 일을 다시 읽었습니다.")}><Icon name="refresh" size={15} /></button>
  </header>;
}

/** 내가 할 일이 없는 대화이다. 파란 고리는 작업 중이고 파란 점은 읽을 것이다. */
export function Follows({ rows, repo = true }: { rows: readonly Follow[]; repo?: boolean }) {
  return <ul className="c53-follows">{rows.map((each) => <li key={each.id}>
    <span className="c53-live" data-unread={each.unread} role="img" aria-label={each.unread ? "읽을 것" : "작업 중"} />
    <button type="button" className="c53-title" onClick={() => toast(`시안입니다. 제품에서는 "${each.title}" 대화를 엽니다.`)}>{each.title}</button>
    <span className="c53-where">{repo && `${folderName(each.repo)} · `}{relativeAge(each.updatedAt, Date.now())} 전</span>
  </li>)}</ul>;
}

/** 할 일 아래의 두 무리이다. 비어 있으면 제목도 없다. */
export function FollowSections({ follows }: { follows: readonly Follow[] }) {
  return <>{[{ title: "읽을 것", unread: true }, { title: "작업 중", unread: false }].map(({ title, unread }) => {
    const rows = follows.filter((each) => each.unread === unread);
    return rows.length > 0 && <section key={title} aria-label={title}><h2>{title} <span className="muted">{rows.length}</span></h2><Follows rows={rows} /></section>;
  })}</>;
}

/** 미룬 일은 접어 둔다. 수는 늘 보인다. */
export function Later({ board }: { board: Board }) {
  if (board.later.length === 0) return null;
  return <details className="c53-later"><summary>미룬 일 {board.later.length}</summary>
    <ul>{board.later.map((each) => <li key={keyOf(each)}><span>{each.item.summary}</span>
      <button type="button" className="button" onClick={() => change({ later: toggled(marks.later, keyOf(each)) })}>지금 보기</button></li>)}</ul>
  </details>;
}

export function Grouped({ demands, render }: { demands: readonly Demand[]; render(demand: Demand): ReactNode }) {
  return <>{GROUPS.map((group) => {
    const rows = demands.filter((each) => groupOf(each) === group.id);
    return rows.length > 0 && <section key={group.id} aria-label={group.title}>
      <h2 title={group.hint}>{group.title} <span className="muted">{rows.length}</span></h2>
      <ul className="c53-list">{rows.map((each) => <Fragment key={keyOf(each)}>{render(each)}</Fragment>)}</ul>
    </section>;
  })}</>;
}
