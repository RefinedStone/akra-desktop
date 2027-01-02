import { useRef, useState } from "react";
import { Icon } from "../../src/renderer/design/icons";
import type { VariantProps } from "../../src/renderer/scenario/scenarioBridge";
import { snapshots, stageName, type Snapshot, type Stage } from "./core";
import "./workspace.css";

type Go = (stage: Stage) => void;
const asks = "V3는 어디까지 됐어?";
const why = "무엇을 확인했어?";

function Actions({ item, go }: { item: Snapshot; go: Go }) {
  const decision = item.decision;
  if (!decision) return null;
  return <div data-testid="v4-decide" className="v4-decision">
    <strong>{decision.question}</strong>
    <div className="v4-actions">{decision.choices.map((choice, i) =>
      <button type="button" key={choice.next} className={i === 0 ? "v4-primary" : "v4-secondary"}
        onClick={() => go(choice.next)}>{choice.label}</button>)}</div>
    <small>이 문제 한 건만 허용합니다. 배포는 포함하지 않습니다.</small>
  </div>;
}

function Proof({ item }: { item: Snapshot }) {
  return <>
    {item.comparison && <div className="v4-models">
      <div><small>내가 고른 값</small><b>{item.comparison[0]}</b></div>
      <Icon name="chevronRight" size={18} />
      <div><small>실제 첫 요청</small><b className={item.tone}>{item.comparison[1]}</b></div>
    </div>}
    <h3>{item.progress ? "판정 근거" : "확인 기록"}</h3>
    <ol className="v4-events">{item.events.map((event) =>
      <li key={event.what}><span className={"v4-mark " + event.tone}><Icon size={14}
        name={({ normal: "clock", warning: "alert", good: "check", quiet: "minus" } as const)[event.tone]} /></span>
        <span>{event.what}</span><small>{event.at}</small></li>)}</ol>
    <details className="v4-proof"><summary>{item.progress ? "판정 문서 발췌" : "기술 확인"}</summary>
      <p>{item.evidence}</p>
    </details>
  </>;
}

function Scenes({ stage, go }: { stage: Stage; go: Go }) {
  const labels: Record<Stage, string> = {
    decision: "기능이 다시 깨짐", sent: "발송 후 응답 없음", review: "수정 PR 도착", merged: "병합 직후",
    restored: "재검사 통과", failed: "재검사 실패", later: "수정 보류", progress: "V3 진행 질문",
    stale: "지난 판정만 남음", same: "파일 이름만 바뀜", unknown: "조회 실패", replaced: "기준을 바꿈", locked: "프로젝트 잠금",
  };
  const follow = snapshots[stage].follow;
  return <div className="v4-demo">
    <label>예시 <select value={stage} onChange={(event) => go(stageName(event.target.value))}>
      {Object.entries(labels).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
    </select></label>
    {follow && <button type="button" onClick={() => go(follow.next)}>{follow.label}<Icon name="chevronRight" /></button>}
    {stage === "merged" && <button type="button" onClick={() => go("failed")}>재검사 실패</button>}
  </div>;
}

export function Workspace({ stage, decideIn, goTo }: VariantProps & { decideIn: "talk" | "sheet" }) {
  const name = stageName(stage);
  const item = snapshots[name];
  const inTalk = decideIn === "talk";
  const root = useRef<HTMLElement>(null);
  const [answer, setAnswer] = useState<"progress" | "proof" | null>(null);
  const [draft, setDraft] = useState("");
  const [hint, setHint] = useState(false);
  const go: Go = (to) => goTo?.(to);
  const jump = (selector: string) => {
    const node = root.current?.querySelector<HTMLElement>(selector);
    node?.focus({ preventScroll: true });
    node?.scrollIntoView({ block: "nearest" });
  };
  const showProof = () => {
    const details = root.current?.querySelector(".v4-sheet details");
    if (details instanceof HTMLDetailsElement) details.open = true;
    jump(".v4-sheet .v4-proof summary");
  };
  const ask = (text: string) => {
    if (text === asks && !item.progress) setAnswer("progress");
    else if (text === why) setAnswer("proof");
    else { setHint(true); return; }
    setDraft("");
    setHint(false);
    requestAnimationFrame(() => jump("[data-testid=v4-answer]"));
  };
  const title = item.progress ? "여러 프로젝트의 일 한 번에 맡기기" : "새 대화에서도 모델 선택 유지";
  const response = <div className="v4-response">
    <h2>{item.title}</h2>
    <p>{item.summary}</p>
  </div>;
  return <section className={"v4 " + (inTalk ? "v4-in-talk" : "v4-on-sheet")} ref={root}>
    <div className="v4-columns">
      <section className="v4-talk" data-testid="v4-talk" aria-label="Akra와 대화">
        <header><b><Icon name="sparkle" size={18} /> Akra</b>
          {item.decision && <button type="button" className="v4-jump" onClick={() => jump(".v4-primary")}>
            <Icon name="alert" size={15} /> 내가 정할 것 1개 <Icon name="chevronRight" size={14} /></button>}
        </header>
        {item.restricted ? <p className="v4-empty"><Icon name="lock" /> {item.summary}</p> : <>
          <div className="v4-feed">
            {item.progress ? <>
              <p className="v4-me">{asks}</p>
              {response}
              <button type="button" className="v4-link" onClick={showProof}>
                <Icon name="book" /> 계획 65 · 1월 2일 판정 <Icon name="chevronRight" size={14} /></button>
            </> : <>
              <p className="v4-me">새 대화에서도 마지막으로 고른 모델을 쓰게 해 줘.</p>
              <p>새 대화를 열고 첫 요청에 선택한 모델이 쓰이는 것까지 확인했습니다.</p>
              <p className="v4-me">{name === "replaced" ? "이제 새 대화는 자동으로 시작해." : "다시 풀리면 알려 줘."}</p>
              <p>{name === "replaced" ? "이전 기준으로는 더 이상 확인하지 않겠습니다." : "문제가 생기면 알려드릴게요. 수정하기 전에 먼저 묻겠습니다."}</p>
              <div className="v4-date">오늘</div>
              {item.approved && <p className="v4-me">이번만 수정하고 검증 후 dev에 병합해 줘.</p>}
              {name === "later" && <p className="v4-me">지금은 수정하지 마.</p>}
              {inTalk ? <>{response}<Actions item={item} go={go} /></> :
                <><p>{item.decision ? "새 대화에서 모델 선택이 풀리는 문제를 확인했습니다. 수정 범위를 정해 주세요." : item.summary}</p>
                  <button type="button" className="v4-link" onClick={() => item.decision ? jump(".v4-primary") : showProof()}>
                    <Icon name="panel" /> {item.decision ? "변경 내용과 선택지 보기" : "확인 기록 보기"} <Icon name="chevronRight" size={14} />
                  </button></>}
            </>}
            {answer && <><p className="v4-me">{answer === "progress" ? asks : why}</p>
              <div aria-live="polite" tabIndex={-1} data-testid="v4-answer">
                {answer === "progress" ? <>
                  <p>{snapshots.progress.summary}</p>
                  <details className="v4-proof"><summary>계획 65 · 1월 2일 판정</summary><p>{snapshots.progress.evidence}</p></details>
                </> : item.evidence}
              </div></>}
          </div>
          <form className="v4-ask" onSubmit={(e) => { e.preventDefault(); ask(draft.trim()); }}>
            <div><input aria-label="예시 질문" placeholder="예시 질문을 골라 보세요" value={draft}
              onChange={(e) => { setHint(false); setDraft(e.target.value); }} />
              <button type="submit" aria-label="말하기" disabled={!draft.trim()}><Icon name="arrowUp" size={18} /></button>
            </div>
            <small>{hint ? "이 시안에서 가능한 질문" : "예시 질문"}
              {!item.progress && <button type="button" onClick={() => ask(asks)}>{asks}</button>}
              <button type="button" onClick={() => ask(why)}>{why}</button>
            </small>
          </form>
        </>}
      </section>
      <aside className="v4-sheet" aria-label="확인한 내용" data-testid="v4-sheet">
        <header><b><Icon name={item.restricted ? "lock" : "folder"} /> {item.restricted ? "잠긴 프로젝트" : "Akra ADE"}</b>
          <span className={"v4-tag " + item.tone}>{item.tag}</span></header>
        <div className="v4-scroll">
          {item.restricted ? <h2>{item.title}</h2> : <>
            <div className="v4-topic"><Icon name={item.progress ? "book" : "target"} size={16} />
              {item.progress ? "계획 65 · V3" : "지켜보는 목표"}</div>
            {inTalk || item.progress ? <h2>{title}</h2> : response}
            {item.progress && <div className="v4-total"><b>3 / 3</b> 프로젝트 병합 <span>직접 응답 미검증</span></div>}
            {!inTalk && item.decision && <Actions item={item} go={go} />}
            <Proof item={item} />
          </>}
        </div>
        <Scenes stage={name} go={go} />
      </aside>
    </div>
  </section>;
}
