// 시안들이 같이 쓰는 부품이다: 상태 한 줄, 지금 할 일, "⋯" 메뉴, 단계와 기록. 값은 제품의 목표 피드에서 읽는다. 단추는 값을 바꾸지
// 않는다: 다음 상태가 있으면 그 단계로 가고, 없으면 무엇을 할지 알린다.
import { useEffect, useState } from "react";

import { askConfirm } from "../../src/renderer/design/askConfirm";
import { Icon } from "../../src/renderer/design/icons";
import { MenuItem, PopMenu } from "../../src/renderer/design/PopMenu";
import type { VariantProps } from "../../src/renderer/scenario/scenarioBridge";
import { criterionSourceLabels, criterionStatusLabels, eventLabels, type Goal, progress, toolPolicyLabel, toolReceiptLabel } from "../../src/renderer/session/goalControl";
import { useGoalFeed } from "../../src/renderer/session/goalFeed";
import { toast, useUiStore } from "../../src/renderer/session/uiStore";
import "./goal.css";

export type GoTo = VariantProps["goTo"];
const mock = (what: string) => toast(`시안입니다. 제품에서는 여기서 "${what}" 를 합니다.`);

export const useGoal = () => useGoalFeed((state) => state.goals?.[0]);
export const needsPerson = (goal: Goal) => goal.phase !== "running";
export const currentOf = (goal: Goal) => goal.tasks[goal.index];

/** 열 때 뜨는 알림이 시안을 가린다. 한 번만 지운다. */
export function useQuietStart() {
  const loaded = useGoalFeed((state) => state.goals !== null);
  useEffect(() => {
    if (!loaded) return;
    const timer = window.setTimeout(() => useUiStore.setState({ toasts: [] }), 150);
    return () => window.clearTimeout(timer);
  }, [loaded]);
}

const STATE: Partial<Record<Goal["phase"], string>> = { review: "계획 확인", running: "실행 중", verify: "결과 확인", blocked: "결정 필요" };

export function State({ goal }: { goal: Goal }) {
  return <span className={needsPerson(goal) ? "c51-state c51-you" : "c51-state"}>{STATE[goal.phase]}</span>;
}

export function Progress({ goal }: { goal: Goal }) {
  const { completed, total } = progress(goal);
  return <span className="c51-progress"><progress aria-label="끝난 단계" value={completed} max={total} />{completed}/{total}</span>;
}

/** 실행 중에 바로 눌러야 하는 것 둘이다. 메뉴에 넣지 않는다. */
export function RunActions() {
  return <>
    <button type="button" className="button" data-testid="c51-pause" onClick={() => mock("일시정지")}>일시정지</button>
    <button type="button" className="button c51-danger" data-testid="c51-stop" onClick={() => void askConfirm("현재 작업의 중단을 요청할까요? 외부 명령의 종료 여부는 별도로 확인해야 합니다.", "작업 중단").then((yes) => { if (yes) mock("작업 중단"); })}>작업 중단</button>
  </>;
}

/** 가끔 쓰는 것이다. 지금 기능은 모두 남는다. */
export function GoalMenu({ goal }: { goal: Goal }) {
  const review = goal.phase === "review";
  return <PopMenu name="목표의 다른 동작" icon="more" testId="c51-menu">{(close) => {
    const item = (label: string, icon?: Parameters<typeof MenuItem>[0]["icon"]) =>
      <MenuItem icon={icon} onClick={() => { close(); mock(label); }}>{label}</MenuItem>;
    return <>
      <h4>진행</h4>
      {item(review ? "자동 승인하고 시작…" : "자동 승인 켜기…", "bolt")}
      {!review && item("상태 재확인", "refresh")}
      {item("새 대화에서 목표 만들기…", "plus")}
      {!review && <><h4>GitHub</h4>
        {goal.phase !== "running" && item("기존 PR로 완료 조건 확인…", "pullRequest")}
        {goal.phase !== "running" && item("이슈로 발행…", "popOut")}</>}
      <h4>ChatGPT 계정</h4>
      {item("계정 확인됨 · 다시 확인", "check")}
      {goal.phase !== "running" && <><hr />
        <MenuItem icon="close" onClick={() => { close(); void askConfirm("이 목표의 남은 작업을 취소할까요?", "목표 취소").then((yes) => { if (yes) mock("목표 취소"); }); }}>목표 취소…</MenuItem></>}
    </>;
  }}</PopMenu>;
}

function Criteria({ goal }: { goal: Goal }) {
  const task = currentOf(goal);
  return <ul className="c51-criteria">{goal.verification?.criteria.map(({ index, source, status }) => {
    const mine = source === "userReview";
    return <li key={index} className={mine ? "c51-mine" : undefined}>
      <Icon name={status === "passed" ? "check" : mine ? "eye" : "alert"} size={14} />
      <span>{task?.acceptanceCriteria[index]}</span>
      <span className="muted">{mine ? "직접 확인하세요" : `${criterionSourceLabels[source]} · ${criterionStatusLabels[status]}`}</span>
    </li>;
  })}</ul>;
}

function PlanSteps({ goal }: { goal: Goal }) {
  return <ol className="c51-plan">{goal.tasks.map((task) => <li key={task.id}><span>{task.title}</span><span className="muted">{task.scope}</span></li>)}</ol>;
}

/** 지금 할 일이다: 무엇을 정하는지, 정할 때 필요한 것, 단추 둘. 상태마다 강조한 단추는 하나이다. `plan` 이 false 이면 단계는 옆에 이미 있다. */
export function Decision({ goal, goTo, plan = true }: { goal: Goal; goTo: GoTo; plan?: boolean }) {
  const [answer, setAnswer] = useState("");
  const [report, setReport] = useState(false);
  const task = currentOf(goal);
  if (goal.phase === "review") {
    return <section className="c51-decision" data-testid="c51-decision">
      <strong>이 계획으로 시작할까요?</strong>
      <p className="muted">{goal.host}에서 {goal.tasks.length}단계를 차례로 합니다. 단계마다 결과를 확인합니다. 도구 승인과 GitHub 발행은 따로 묻습니다.</p>
      {plan && <PlanSteps goal={goal} />}
      <div className="c51-actions">
        <button type="button" className="button primary" data-testid="c51-primary" onClick={() => goTo?.("running")}>계획 승인 및 실행</button>
        <button type="button" className="button" onClick={() => mock("계획 수정")}>계획 수정</button>
      </div>
    </section>;
  }
  if (goal.phase === "verify") {
    const criteria = goal.verification?.criteria ?? [];
    const left = criteria.filter(({ status }) => status !== "passed").length;
    return <section className="c51-decision" data-testid="c51-decision">
      <strong>{task?.id} 결과가 맞습니까?</strong>
      <p className="muted">완료 기준 {criteria.length}개 중 {criteria.length - left}개가 통과했습니다. {left}개는 직접 확인하세요.</p>
      <Criteria goal={goal} />
      {report && <pre className="c51-report">{goal.report}</pre>}
      <div className="c51-actions">
        <button type="button" className="button primary" data-testid="c51-primary"
          onClick={() => void askConfirm("외부 실행 종료와 이 단계의 완료 기준을 직접 검증했습니까? 확인하면 다음 단계로 진행합니다.", "통과").then((yes) => { if (yes) goTo?.("blocked"); })}>검증 통과 확인</button>
        <button type="button" className="button" onClick={() => mock("보완 요청")}>보완 요청</button>
        <button type="button" className="link-button c51-end" aria-expanded={report} onClick={() => setReport(!report)}>{report ? "보고 접기" : "보고 보기"}</button>
      </div>
    </section>;
  }
  if (goal.phase === "blocked") {
    return <form className="c51-decision" data-testid="c51-decision" onSubmit={(event) => { event.preventDefault(); if (answer.trim()) mock("답을 보내고 이 단계를 계속하기"); }}>
      <strong>{goal.decisionQuestion}</strong>
      <p className="muted">{task?.id} · {task?.title}. 답은 남은 단계에 모두 적용합니다. 비밀번호나 키는 쓰지 마세요.</p>
      <textarea aria-label="목표 결정 답변" rows={2} value={answer} placeholder="예: 정액 쿠폰을 먼저 뺀다" onChange={(event) => setAnswer(event.target.value)} />
      <div className="c51-actions">
        <button type="submit" className="button primary" data-testid="c51-primary" disabled={!answer.trim()}>답변하고 계속</button>
      </div>
    </form>;
  }
  return null;
}

export function Steps({ goal }: { goal: Goal }) {
  return <ol className="c51-steps">{goal.tasks.map((task, i) => {
    const state = i < goal.index ? "done" : i === goal.index && goal.phase !== "review" ? "now" : "next";
    return <li key={task.id} data-state={state} aria-current={state === "now" ? "step" : undefined}>
      <span className="c51-dot">{state === "done" ? <Icon name="check" size={12} /> : i + 1}</span>
      <details>
        <summary>{task.title}</summary>
        <p className="muted">범위 · {task.scope}</p>
        <p className="muted">산출물 · {task.deliverables?.join(", ")}</p>
        <ul>{task.acceptanceCriteria.map((text) => <li key={text}>{text}</li>)}</ul>
      </details>
    </li>;
  })}</ol>;
}

const minutes = (at?: number | null) => at ? `${Math.max(1, Math.round((Date.now() - at) / 60_000))}분` : "미확인";

export function RunInfo({ goal }: { goal: Goal }) {
  return <dl className="c51-info">
    <dt>실행 위치</dt><dd>{goal.host}</dd>
    <dt>경과</dt><dd>{minutes(goal.startedAt)}</dd>
    <dt>마지막 진척</dt><dd>{goal.answerProgressAt ? minutes(goal.answerProgressAt) + " 전" : "없음"}</dd>
    <dt>도구 요청</dt><dd>{goal.calls}회{goal.toolReceipt && ` · ${toolReceiptLabel(goal.toolReceipt)}`}</dd>
    <dt>권한</dt><dd>{toolPolicyLabel(goal)}</dd>
    {goal.decisions?.map(({ taskId, choice, reason }) => [<dt key="t">결정 · {taskId}</dt>, <dd key="d">{choice} — {reason}</dd>])}
  </dl>;
}

export function Log({ goal }: { goal: Goal }) {
  return <ol className="c51-log">{goal.events.toReversed().map((event) => <li key={event.message}>
    <time>{new Date(event.at).toLocaleTimeString("ko-KR", { hour: "2-digit", minute: "2-digit" })}</time>
    <span className="muted">{eventLabels[event.kind ?? "status"]}</span><span>{event.message}</span></li>)}</ol>;
}

/** 단계, 실행 정보, 기록이다. 한 번에 하나만 보인다. */
export function Details({ goal, start = null, steps = true }: { goal: Goal; start?: "steps" | null; steps?: boolean }) {
  const [tab, setTab] = useState<"steps" | "info" | "log" | null>(start);
  const tabs = [...(steps ? [["steps", `단계 ${goal.tasks.length}`] as const] : []), ["info", "실행 정보"] as const, ["log", `기록 ${goal.events.length}`] as const];
  return <div className="c51-details">
    <div className="c51-tabs" role="group" aria-label="목표 상세">{tabs.map(([id, label]) =>
      <button key={id} type="button" aria-expanded={tab === id} data-testid={`c51-tab-${id}`} onClick={() => setTab(tab === id ? null : id)}>{label}</button>)}</div>
    {tab === "steps" && <Steps goal={goal} />}
    {tab === "info" && <RunInfo goal={goal} />}
    {tab === "log" && <Log goal={goal} />}
  </div>;
}
