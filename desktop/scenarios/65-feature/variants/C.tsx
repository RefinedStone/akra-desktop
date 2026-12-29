// 고른 화면 C 에서 큰 일 하나를 시킨 모습이다. 왼쪽은 Akra 하나와의 대화이고, 오른쪽 한 장은 그 일의 살아 있는 기획이다.
import { useEffect, useRef, useState, type FormEvent } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { remoteHostStore } from "../../../src/renderer/session/desktopStore";
import { showDot, useUiStore } from "../../../src/renderer/session/uiStore";
import { choose, finished, keepRoom, needsMe, nextLine, open, ROOM, say, tick, worldAt, type Chunk, type ChunkState, type Place, type World } from "../core";
import "../../65-context/context.css";
import "../feature.css";

function useWorld(stage: string) {
  const [world, setWorld] = useState<World>(() => worldAt(stage));
  const [live, setLive] = useState(false);
  useEffect(() => {
    if (!live) return;
    const timer = setInterval(() => setWorld(tick), 1000);
    return () => clearInterval(timer);
  }, [live]);
  const go = (change: (before: World) => World) => { setWorld(change); setLive(true); };
  return { world, live, go };
}

function Pour({ world, live, go }: ReturnType<typeof useWorld>) {
  const suggestion = nextLine(world);
  const [typed, setTyped] = useState<string | null>(null);
  const value = (typed ?? suggestion ?? "").trim();
  const submit = (event: FormEvent) => { event.preventDefault(); if (value) { go((before) => say(before, value)); setTyped(null); } };
  const hint = !world.goal ? "엔터를 눌러 시작하세요." : needsMe(world) ? "위의 그림에서 하나를 고르세요." : world.final === 0 ? "끝났습니다." : "만드는 중에도 말할 수 있습니다. 엔터를 눌러 보세요.";
  return (
    <form className="cx-pour" onSubmit={submit}>
      <div className="cx-line">
        <input className="cx-input" value={typed ?? suggestion ?? ""} onChange={(event) => setTyped(event.target.value)} aria-label="Akra 에게 말하기" placeholder="무엇이든 말하세요" data-testid="feature-input"
          onKeyDown={(event) => { if (event.key === "Enter" && event.nativeEvent.isComposing) event.preventDefault(); }} />
        <button type="submit" className="primary" disabled={!value}>말하기</button>
      </div>
      <div className="cx-line cx-small">
        <span className="cx-grow">{hint}</span>
        {!live && world.goal && world.final !== 0 && <button type="button" onClick={() => go((before) => before)} data-testid="feature-resume">이어서 보기</button>}
      </div>
    </form>
  );
}

const PLACES: readonly { readonly id: Place; readonly label: string }[] = [{ id: "below", label: "체험 소개 바로 아래" }, { id: "page", label: "따로 모은 페이지" }];

function Choice({ onPick }: { onPick: (place: Place) => void }) {
  return (
    <div className="cx-ask" data-testid="feature-choice">
      <p>후기를 어디에 보일까요?</p>
      <div className="fx-places">
        {PLACES.map((each) => (
          <button key={each.id} type="button" onClick={() => onPick(each.id)} data-testid={`feature-place-${each.id}`}>
            <span className="fx-wire" data-place={each.id} aria-hidden="true">{Array.from({ length: 6 }, (_, at) => <i key={at} />)}</span>
            {each.label}
          </button>
        ))}
      </div>
    </div>
  );
}

/** 사용자의 말이다. 누가 만드는지, 몇 번 물었는지는 보이지 않는다. */
const STATE: Record<ChunkState, string> = { wait: "기다림", building: "만드는 중", looking: "확인 중", again: "고치는 중", done: "합침", dropped: "뺌" };

function ChunkRow({ chunk, index }: { chunk: Chunk; index: number }) {
  return (
    <li className="fx-chunk" data-state={chunk.state} data-testid={`feature-chunk-${chunk.id}`}>
      <span className="fx-number">{index}</span>
      <span className="cx-grow">{chunk.title}{chunk.note && <span className="fx-note">{chunk.note}</span>}</span>
      <span className="fx-state">{STATE[chunk.state]}</span>
    </li>
  );
}

function Decisions({ world }: { world: World }) {
  return (
    <ul className="fx-decisions">
      {world.decisions.map((each) => (
        <li key={each.id} data-by={each.by} data-open={!each.answer || undefined} data-changed={each.changed || undefined}>
          <span className="fx-ask">{each.ask}</span>
          <span className="cx-grow">{each.answer || (each.by === "나" ? "정해 주세요" : "조사 중")}</span>
          <span className="cx-dim">{each.by === "나" && each.answer ? "내가 정함" : each.from}</span>
        </li>
      ))}
    </ul>
  );
}

/** 기존 dot 방을 옆 칸에 연다. 이 화면은 방의 말을 다시 그리지 않는다. */
function useRoom(world: World) {
  useEffect(() => useUiStore.setState({ remoteAgents: true }), []);
  useEffect(() => {
    keepRoom(world.room);
    remoteHostStore(ROOM.host).setState((state) => ({ dotRefreshes: { ...state.dotRefreshes, [ROOM.roomId]: world.room.length } }));
  }, [world.room]);
}

export function LivePlan({ stage }: Pick<VariantProps, "stage">) {
  const state = useWorld(stage);
  const { world, go } = state;
  useRoom(world);
  const talk = useRef<HTMLDivElement>(null);
  const lines = world.said.length + (needsMe(world) ? 1 : 0);
  useEffect(() => { talk.current?.scrollTo({ top: talk.current.scrollHeight }); }, [lines]);
  const total = world.chunks.filter((each) => each.state !== "dropped").length;
  const plan = world.decisions.length > 0 && <><h3>정한 것</h3><Decisions world={world} /></>;
  const mine = world.decisions.filter((each) => each.by === "나" && each.answer).length;
  return (
    <section className="cx" data-testid="feature-talk">
      <div className="cx-col cx-talk">
        <div className="cx-head"><h2>Akra <span className="cx-dim">프로젝트 214개</span></h2></div>
        <div className="cx-scroll cx-said" ref={talk}>
          {!world.said.length && <p className="cx-dim">큰 일을 한마디로 맡겨 보세요.</p>}
          {world.said.map((each, index) => (each.who === "me" ? <p key={index} className="cx-me">{each.text}</p> : <div key={index} className="cx-akra">{each.tag && <b>{each.tag}</b>}<p>{each.text}</p></div>))}
          {needsMe(world) && <Choice onPick={(place) => go((before) => choose(before, place))} />}
        </div>
        <Pour {...state} />
      </div>
      <div className="cx-col" data-testid="feature-plan">
        <div className="cx-scroll cx-sheet fx-sheet">
          {!world.goal && <p className="cx-dim">맡긴 일의 기획이 여기에서 자랍니다.</p>}
          {world.goal && <>
            <div className="cx-line">
              <p className="fx-goal cx-grow">{world.goal}</p>
              <button type="button" className="fx-link" onClick={() => showDot(ROOM.host, ROOM.dotId)} data-testid="feature-open-room">dot 방 열기</button>
            </div>
            <p className="cx-dim">말랭이 체험{world.decisions.length > 0 && ` · 정한 것 ${world.decisions.length - open(world).length}/${world.decisions.length}`}{total > 0 && ` · 조각 ${finished(world)}/${total}`}{mine > 0 && ` · 내가 정한 것 ${mine}`}</p>
            {world.desk && <p className="fx-desk">{world.desk.doing}</p>}
            {total > 0 && <>
              <h3>조각</h3>
              <ol className="fx-chunks">{world.chunks.map((each, index) => <ChunkRow key={each.id} chunk={each} index={index + 1} />)}</ol>
              {!!world.final && <p className="fx-desk">합친 것을 정한 것과 처음부터 다시 확인하고 있습니다</p>}
            </>}
            {total === 0 && plan}
            {total > 0 && plan}
          </>}
        </div>
      </div>
    </section>
  );
}
