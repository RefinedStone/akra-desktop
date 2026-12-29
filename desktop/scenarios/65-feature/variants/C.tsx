// 고른 화면 C 이다. 왼쪽은 Akra 하나와의 대화이고, 오른쪽 한 장은 부품의 목록을 그대로 그린다. 이 파일은 어떤 일인지 모른다.
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { remoteHostStore } from "../../../src/renderer/session/desktopStore";
import { openSettings, showDot, useUiStore } from "../../../src/renderer/session/uiStore";
import { keepRoom, ROOM, type RoomLine } from "../core";
import { canDo, useEngines } from "../engines";
import { EXAMPLES, pass, pick, stateAt, tell, view, type Block, type State, type View } from "../sheet";
import "../../65-context/context.css";
import "../feature.css";

function useJob(stage: string, paused: boolean) {
  const [state, setState] = useState<State>(() => stateAt(stage));
  const [live, setLive] = useState(false);
  useEffect(() => {
    if (!live || paused) return;
    const timer = setInterval(() => setState(pass), 1000);
    return () => clearInterval(timer);
  }, [live, paused]);
  const go = (change: (before: State) => State) => { setState(change); setLive(true); };
  return { shown: view(state), live, go };
}

function Pour({ shown, live, go }: ReturnType<typeof useJob>) {
  const [typed, setTyped] = useState<string | null>(null);
  const value = (typed ?? shown.next ?? "").trim();
  const started = shown.said.length > 0;
  const nowhere = useEngines((state) => canDo("plan", state.on).length === 0);
  // 끄면 새 일만 받지 않는다. 하던 일은 멈춰 있고, 바꾸는 말은 받는다.
  const closed = nowhere && !started;
  const submit = (event: FormEvent) => { event.preventDefault(); if (value && !closed) { go((before) => tell(before, value)); setTyped(null); } };
  const hint = closed ? "기획할 곳이 꺼져 있습니다. Codex 를 켜 주세요." : nowhere && !shown.over ? "검토할 곳이 꺼져 있어 멈췄습니다. 바꿀 것은 지금도 말할 수 있습니다." : !started ? "엔터를 누르거나, 위에서 다른 말을 고르세요." : shown.ask ? "위에서 하나를 고르세요." : shown.over ? "끝났습니다. 새로 고치면 다른 일을 볼 수 있습니다." : "하는 중에도 말할 수 있습니다.";
  return (
    <form className="cx-pour" onSubmit={submit}>
      <div className="cx-line">
        <input className="cx-input" value={typed ?? shown.next ?? ""} onChange={(event) => setTyped(event.target.value)} aria-label="Akra 에게 말하기" placeholder="무엇이든 말하세요" data-testid="feature-input"
          onKeyDown={(event) => { if (event.key === "Enter" && event.nativeEvent.isComposing) event.preventDefault(); }} />
        <button type="submit" className="primary" disabled={!value || closed}>말하기</button>
      </div>
      <div className="cx-line cx-small">
        <span className="cx-grow">{hint}</span>
        {nowhere && <button type="button" onClick={() => openSettings("chat")} data-testid="feature-open-settings">설정 열기</button>}
        {!live && started && !shown.over && <button type="button" onClick={() => go((before) => before)} data-testid="feature-resume">이어서 보기</button>}
      </div>
    </form>
  );
}

function Ask({ ask, onPick }: { ask: NonNullable<View["ask"]>; onPick: (id: string) => void }) {
  return (
    <div className="cx-ask" data-testid="feature-choice">
      <p>{ask.text}</p>
      <div className="fx-places">
        {ask.options.map((each) => (
          <button key={each.id} type="button" onClick={() => onPick(each.id)} data-testid={`feature-pick-${each.id}`}>
            {each.wire && <span className="fx-wire" data-place={each.wire} aria-hidden="true">{Array.from({ length: 6 }, (_, at) => <i key={at} />)}</span>}
            {each.label}
          </button>
        ))}
      </div>
    </div>
  );
}

function body(block: Block): ReactNode {
  switch (block.kind) {
    case "text":
      return <p className={block.title ? "fx-text" : "fx-now"}>{block.text}</p>;
    case "list":
      return (
        <ol className="fx-list">
          {block.items.map((each) => (
            <li key={each.text} data-tone={each.tone}>
              <span className="cx-grow"><span className="fx-name">{each.text}</span>{each.note && <span className="fx-note">{each.note}</span>}</span>
              {each.state && <span className="fx-state">{each.state}</span>}
            </li>
          ))}
        </ol>
      );
    case "facts":
      return <ul className="fx-facts">{block.rows.map((each) => <li key={each.name} data-tone={each.tone}><span className="fx-ask">{each.name}</span><span className="cx-grow">{each.value}</span><span className="cx-dim">{each.from}</span></li>)}</ul>;
    case "table":
      return (
        <table className="fx-table">
          <thead><tr>{block.columns.map((each) => <th key={each}>{each}</th>)}</tr></thead>
          <tbody>{block.rows.map((row) => <tr key={row[0]}>{row.map((cell, at) => <td key={block.columns[at]}>{cell}</td>)}</tr>)}</tbody>
        </table>
      );
  }
}

function BlockView({ block }: { block: Block }) {
  if (block.folded) return <details className="fx-block" data-testid={`feature-block-${block.id}`}><summary>{block.title}</summary>{body(block)}</details>;
  return <div className="fx-block" data-testid={`feature-block-${block.id}`}>{block.title && <h3>{block.title}</h3>}{body(block)}</div>;
}

/** 기존 dot 방을 옆 칸에 연다. 이 화면은 방의 말을 다시 그리지 않는다. */
function useRoom(room: readonly RoomLine[]) {
  useEffect(() => useUiStore.setState({ remoteAgents: true }), []);
  useEffect(() => {
    keepRoom(room);
    remoteHostStore(ROOM.host).setState((state) => ({ dotRefreshes: { ...state.dotRefreshes, [ROOM.roomId]: room.length } }));
  }, [room.length]);
}

export function LiveSheet({ stage }: Pick<VariantProps, "stage">) {
  const nowhere = useEngines((state) => canDo("plan", state.on).length === 0);
  const job = useJob(stage, nowhere);
  const { shown, go } = job;
  useRoom(shown.room);
  const dotOn = useEngines((state) => state.on.includes("dot"));
  // 던진 적이 있으면 dot 을 꺼도 방을 열 수 있다. 이미 던진 것은 계속 보기 때문이다.
  const [threw, setThrew] = useState(false);
  if (dotOn && shown.room.length > 0 && !threw) setThrew(true);
  const talk = useRef<HTMLDivElement>(null);
  const lines = shown.said.length + (shown.ask ? 1 : 0);
  useEffect(() => { talk.current?.scrollTo({ top: talk.current.scrollHeight }); }, [lines]);
  return (
    <section className="cx" data-testid="feature-talk">
      <div className={shown.goal ? "cx-col cx-talk" : "cx-col fx-alone"}>
        <div className="cx-head"><h2>Akra <span className="cx-dim">프로젝트 214개</span></h2></div>
        <div className="cx-scroll cx-said" ref={talk}>
          {!shown.said.length && <div className="fx-examples">{EXAMPLES.map((each) => <button key={each} type="button" disabled={nowhere} onClick={() => go((before) => tell(before, each))}>{each}</button>)}</div>}
          {shown.said.map((each, index) => (each.who === "me" ? <p key={index} className="cx-me">{each.text}</p> : <div key={index} className="cx-akra">{each.tag && <b>{each.tag}</b>}<p>{each.text}</p></div>))}
          {shown.ask && <Ask ask={shown.ask} onPick={(id) => go((before) => pick(before, id))} />}
        </div>
        <Pour {...job} />
      </div>
      {shown.goal && (
        <div className="cx-col" data-testid="feature-sheet">
          <div className="cx-scroll cx-sheet fx-sheet">
            <div className="cx-line">
              <p className="fx-goal cx-grow">{shown.goal}</p>
              {threw && <button type="button" className="fx-link" onClick={() => showDot(ROOM.host, ROOM.dotId)} data-testid="feature-open-room">dot 방 열기</button>}
            </div>
            <p className="cx-dim">{shown.project}</p>
            {shown.blocks.map((each) => <BlockView key={each.id} block={each} />)}
          </div>
        </div>
      )}
    </section>
  );
}
