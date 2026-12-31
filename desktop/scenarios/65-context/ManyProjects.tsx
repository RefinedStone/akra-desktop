import { useEffect, useRef, useState, type KeyboardEvent } from "react";

import { PROJECT_COUNT } from "./core";
import { PART_QUESTIONS, TASK_QUESTIONS, TASKS, title, type ManyStage } from "./many";
import "./many.css";

function Tabs({ count, current, status, select }: {
  count: number; current: number; status(index: number): string; select(index: number): void;
}) {
  const bar = useRef<HTMLDivElement>(null);
  const key = (event: KeyboardEvent, index: number) => {
    const next = ({ ArrowLeft: (index + count - 1) % count, ArrowRight: (index + 1) % count, Home: 0, End: count - 1 } as Record<string, number>)[event.key];
    if (next === undefined) return;
    event.preventDefault();
    select(next);
    bar.current?.querySelectorAll("button")[next]?.focus({ preventScroll: true });
  };
  useEffect(() => {
    const strip = bar.current;
    const tab = strip?.querySelectorAll("button")[current];
    if (!strip || !tab) return;
    const dx = tab.getBoundingClientRect().left - strip.getBoundingClientRect().left;
    if (dx < 0) strip.scrollLeft += dx;
    else if (dx + tab.offsetWidth > strip.clientWidth) strip.scrollLeft += dx + tab.offsetWidth - strip.clientWidth;
  }, [current, count]);
  return <div className="cx-projects">
    <div ref={bar} role="tablist" aria-label="말한 프로젝트" className="cx-tabs">
      {TASKS.slice(0, count).map((_, i) => <button type="button" key={i} role="tab" aria-selected={current === i}
        tabIndex={current === i ? 0 : -1} id={`tab-${i}`} aria-controls="current-project" data-testid={`project-${i}`}
        onClick={() => select(i)} onKeyDown={(event) => key(event, i)}>
        <span>{title(i)}</span><small>{status(i)}</small>
      </button>)}
    </div>
    <span className="cx-dim">그 밖 {PROJECT_COUNT - count}개</span>
  </div>;
}

export function ManyProjects({ stage, startWithMap }: { stage: ManyStage; startWithMap: boolean }) {
  const [map, setMap] = useState(startWithMap);
  const [grouped, setGrouped] = useState(stage !== "questions");
  const [scene, setScene] = useState(stage);
  const [answers, setAnswers] = useState<Record<string, string>>({});
  const [pinned, setPinned] = useState<number | null>(stage === "typing" ? 1 : stage === "twelve" ? 11 : null);
  const [task, setTask] = useState(0);
  const [finished, setFinished] = useState(stage === "twelve");
  const [draft, setDraft] = useState(stage === "typing" ? "예약한 날짜를 바꾸면 " : "");
  const [spoken, setSpoken] = useState<string[]>([]);
  const input = useRef<HTMLInputElement>(null);
  const timer = useRef<number | null>(null);
  const count = scene === "twelve" ? 12 : 3;
  const [recent, setRecent] = useState(0);
  const current = pinned ?? recent;
  const item = TASKS[current]!;
  const questions = scene === "unknown" ? PART_QUESTIONS : (scene === "questions" || scene === "together") ? TASK_QUESTIONS : [];
  const open = questions.filter((q) => !answers[q.id]);
  const answer = (id: string, label: string) => {
    if (answers[id]) return;
    // 내가 누르던 단추가 없어질 때만 초점을 옮긴다. 다른 창의 답은 입력을 끊지 않는다.
    if (document.getElementById(id)?.contains(document.activeElement)) {
      const next = open.find((question) => question.id !== id);
      if (next) jump(next.id);
      else input.current?.focus({ preventScroll: true });
    }
    setAnswers((old) => old[id] ? old : { ...old, [id]: label });
  };
  const select = (index: number | null) => { setPinned(index); setTask(0); };
  const status = (index: number) => {
    if (open.some((q) => q.tag === title(index))) return "답을 기다림";
    if (finished && index === 2) return "끝남";
    return TASKS[index]!.progress;
  };
  const showOtherCompletion = () => {
    if (finished || timer.current !== null) return;
    timer.current = window.setTimeout(() => setFinished(true), 1200);
  };
  useEffect(() => () => { if (timer.current !== null) window.clearTimeout(timer.current); }, []);
  useEffect(() => {
    const first = questions[0];
    if (first) document.getElementById(first.id)?.scrollIntoView({ block: "nearest" });
  }, [scene]);
  const jump = (id: string) => {
    const question = document.getElementById(id);
    question?.scrollIntoView({ block: "nearest" });
    question?.querySelector("button")?.focus({ preventScroll: true });
  };
  return <section className="cx cx-many" data-testid="context-talk">
    <div className="cx-col cx-talk">
      <div className="cx-head">
        <h2>Akra <span className="cx-dim">프로젝트 {PROJECT_COUNT}개</span></h2>
        <button type="button" onClick={() => setMap(!map)} aria-pressed={map}>{map ? "한 장 보기" : "구조 보기"}</button>
      </div>
      {grouped && open.length > 0 && <nav aria-label="정할 것" className="cx-jumps" data-testid="decisions">
        <b>정할 것 {open.length}개</b>
        {open.map((q) => <button key={q.id} type="button" onClick={() => jump(q.id)}>
          {q.tag === "프로젝트를 모름" ? q.text : q.tag}
        </button>)}
      </nav>}
      <div className="cx-scroll cx-said">
        <p className="cx-me">키캡에 환불을 넣고 말랭이 예약 화면을 고쳐 줘. 별빛 서점은 절판한 책을 표시해 줘.</p>
        <p className="cx-akra">세 프로젝트에 맡겼습니다. 따로 진행할게요.</p>
        {scene === "unknown" && <p className="cx-me">버튼도 키워 줘. 알림도 넣고.</p>}
        {questions.map((q) => <div className="cx-ask" id={q.id} key={q.id} data-closed={!!answers[q.id]}>
          <b>{q.tag}</b><p>{q.text}</p>
          <div role="status" className="cx-state">{answers[q.id] && `${q.tag} · ${answers[q.id]}`}</div>
          {!answers[q.id] && <div className="cx-line">
            {q.choices.map((choice) => <button type="button" key={choice} onClick={() => answer(q.id, choice)}>{choice}</button>)}
          </div>}
        </div>)}
        {scene === "typing" && <p>예약 날짜를 바꾸는 방법도 정할 수 있어요.</p>}
        {scene === "twelve" && <p className="cx-me">나머지 아홉 프로젝트의 진행 상황도 보여 줘.</p>}
        {spoken.map((line, index) => <p className="cx-me" key={index}>{line}</p>)}
        <div role="status" className="cx-state">{finished && "별빛 서점에서 절판 표시를 확인했습니다."}</div>
      </div>
      <form className="cx-pour" onSubmit={(event) => {
        event.preventDefault();
        if (!draft.trim()) return;
        // 시안은 사용자가 이름을 직접 말했을 때만 한 장이 따라간다.
        const target = TASKS.slice(0, count).findIndex((task) => draft.includes(task.name) && !("hint" in task));
        if (target >= 0) setRecent(target);
        setSpoken((before) => [...before, draft]);
        setDraft("");
      }}>
        <div className="cx-line">
          <input ref={input} className="cx-input" data-testid="context-input" aria-label="Akra 에게 말하기" value={draft}
            onChange={(event) => { setDraft(event.target.value); if (scene === "typing") showOtherCompletion(); }}
            onCompositionStart={() => { if (scene === "typing") showOtherCompletion(); }}
            onKeyDown={(event) => { if (event.key === "Enter" && event.nativeEvent.isComposing) event.preventDefault(); }}
            placeholder="어느 프로젝트든 말씀하세요" />
          <button type="submit" className="primary" disabled={!draft.trim()}>말하기</button>
        </div>
        <div className="cx-demo cx-line">
          {scene === "running" && <button type="button" onClick={() => setScene("questions")}>물음 두 개 받기</button>}
          {questions.length > 0 && <button type="button" onClick={() => setGrouped(!grouped)}>{grouped ? "대화에만 두기" : "위에도 모아 보기"}</button>}
          {scene === "unknown" && open.length > 0 && <button type="button" onClick={() => answer(open[0]!.id, "다른 창에서 키캡을 고름")}>다른 창에서 답하기</button>}
          {questions.length > 0 && open.length === 0 && <button type="button" onClick={() => {
            if (scene !== "unknown") setScene("unknown");
            else { setScene("typing"); select(1); }
          }}>{scene === "unknown" ? "글 고치기" : "프로젝트를 모르는 부탁 두 개"}</button>}
          {scene === "typing" && (finished
            ? <button type="button" onClick={() => setScene("twelve")}>프로젝트 12개 보기</button>
            : <span>입력하는 동안 별빛 서점의 일이 끝납니다.</span>)}
          {scene === "twelve" && <span>탭에서 방향키나 Home, End로 옮겨 보세요.</span>}
        </div>
      </form>
    </div>
    <div className="cx-col" data-testid={map ? "context-map" : "context-sheet"}>
      <Tabs count={count} current={current} status={status} select={select} />
      <div className="cx-follow cx-line"><span className="cx-dim">{pinned === null ? "최근 대화를 따라가는 중" : "보는 중인 한 장만 고정됨"}</span>
        {pinned !== null && <button type="button" onClick={() => select(null)}>대화 따라가기</button>}
      </div>
      <div key={current} className="cx-scroll cx-sheet" role="tabpanel" aria-labelledby={`tab-${current}`} id="current-project">
        <h3>{title(current)}</h3>
        {current === 0 && <select value={task} aria-label="키캡의 일" onChange={(event) => { setTask(Number(event.target.value)); setPinned(0); }}>
          <option value={0}>주문 환불 · {status(0)}</option><option value={1}>포장 안내 · 끝남</option><option value={2}>색상 추천 · 그만둠</option>
        </select>}
        <p className="cx-goal">{[item.goal, "포장 방법을 주문에 표시한다", "어울리는 색을 추천한다"][task]}</p>
        <p className="cx-state">{[status(current), "끝남", "그만둠"][task]}</p>
        {map && <h3>봇 · {task === 0 && !["끝남", "그만둠"].includes(status(current)) ? status(current) : "쉬는 중"}</h3>}
        <details className="cx-context">
          <summary>맥락 · {title(current)}</summary>
          <p>{item.note}</p>
        </details>
      </div>
    </div>
  </section>;
}
