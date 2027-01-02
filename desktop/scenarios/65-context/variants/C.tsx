// 고른 시안 C · 대화와 따라오는 한 장: Akra 하나와 말한다. 오른쪽 종이는 지금 이야기하는 프로젝트로 저절로 바뀐다.
// "구조 보기" 를 누르면 오른쪽이 맥락과 봇의 지도로 바뀐다 (시안 D). 대화는 그대로이다.
import { isMany } from "../many";
import { ManyProjects } from "../ManyProjects";
import { useState } from "react";

import type { VariantProps } from "../../../src/renderer/scenario/scenarioBridge";
import { botName, nameOf, PROJECT_COUNT, PROJECTS, type Piece, type ProjectId, type World } from "../core";
import { AskCard, BotCard, Line, PieceRow, Pour, useEnd, useWorld, type Live } from "../shared";

const Lock = ({ project }: { project: ProjectId }) => (PROJECTS[project].locked ? <span className="cx-lock"> 잠김</span> : null);

function Sheet({ state: { world, look } }: { state: Live }) {
  const { focus, opened } = world;
  const here = <T extends { project: ProjectId }>(list: readonly T[]) => list.filter((each) => each.project === focus);
  return (
    <div className="cx-col" data-testid="context-sheet">
      <div className="cx-tabs">
        {opened.map((id) => <button key={id} type="button" aria-pressed={focus === id} onClick={() => look(id)}>{nameOf(id)}{world.bots.some((each) => each.project === id) && <span className="cx-live" aria-label="일하는 중" />}</button>)}
        {opened.length > 0 && <span className="cx-dim">그 밖 {PROJECT_COUNT - opened.length}개</span>}
      </div>
      <div className="cx-scroll cx-sheet">
        {!focus && <p className="cx-dim">말하면 그 프로젝트가 여기에 나옵니다.</p>}
        {focus && <>
          {here(world.wants).length > 0 && <h3>내가 원하는 것</h3>}
          <ul className="cx-wants">{here(world.wants).map((each) => <li key={each.id}><p>{each.text}</p><span className="cx-state" data-state={each.state}>{each.state === "true" ? "확인됨" : "일하는 중"}</span>{each.note && <span className="cx-dim"> · {each.note}</span>}</li>)}</ul>
          {here(world.bots).length > 0 && <><h3>지금 부른 봇</h3><ul className="cx-bots">{here(world.bots).map((each) => <BotCard key={each.id} bot={each} />)}</ul></>}
          <h3>맥락 <span className="cx-dim">대화 {PROJECTS[focus].talks}개에서 온 조각. 어느 봇이든 빌려 갑니다.</span></h3>
          <ul className="cx-pieces">{here(world.pieces).toReversed().map((each) => <PieceRow key={each.id} piece={each} />)}</ul>
        </>}
      </div>
    </div>
  );
}

/** 서랍의 조각이다. 지금 어느 봇이 빌려 갔는지 보인다. 빌려도 제자리에 있다. */
function Shelved({ piece, world }: { piece: Piece; world: World }) {
  const lentTo = world.bots.filter((bot) => (bot.state === "working" || bot.state === "checking") && bot.borrowed.some((lent) => lent.id === piece.id));
  return (
    <li className="cx-piece" data-lent={lentTo.length > 0 || undefined} data-new={piece.at !== undefined || undefined}>
      <span className="cx-grow">{piece.text}{piece.old && <span className="cx-dim"> · 다시 봐야 함</span>}{lentTo.length > 0 && <span className="cx-to">{lentTo.map(botName).join(", ")}이 빌림</span>}</span>
    </li>
  );
}

function Map({ world }: { world: World }) {
  const shelves = (Object.keys(PROJECTS) as ProjectId[]).filter((id) => world.opened.includes(id) || world.bots.some((bot) => bot.borrowed.some((each) => each.project === id)));
  return <>
    <div className="cx-col" data-testid="context-map">
      <h2>맥락 <span className="cx-dim">남습니다. 봇의 것이 아닙니다.</span></h2>
      <div className="cx-scroll">
        {shelves.map((id) => (
          <div key={id} className="cx-shelf" data-focus={world.focus === id || undefined}>
            <h3>{nameOf(id)}<Lock project={id} /></h3>
            <ul>{world.pieces.filter((each) => each.project === id).map((each) => <Shelved key={each.id} piece={each} world={world} />)}</ul>
          </div>
        ))}
        <p className="cx-dim">{shelves.length ? "그 밖" : "프로젝트"} {PROJECT_COUNT - shelves.length}개는 물을 때 꺼냅니다.</p>
      </div>
    </div>
    <div className="cx-col">
      <h2>봇 <span className="cx-dim">{world.gone ? `${world.gone}개가 일하고 사라졌습니다.` : "일하고 사라집니다."}</span></h2>
      <div className="cx-scroll">
        {!world.bots.length && <p className="cx-dim">지금 봇은 없습니다. 프로젝트와 역할을 붙여 그때 만듭니다.</p>}
        <ul className="cx-bots">{world.bots.map((each) => <BotCard key={each.id} bot={each} />)}</ul>
      </div>
    </div>
  </>;
}

export function OneTalk({ stage, startWithMap = false }: Pick<VariantProps, "stage"> & { startWithMap?: boolean }) {
  return isMany(stage) ? <ManyProjects stage={stage} startWithMap={startWithMap} /> : <Single stage={stage} startWithMap={startWithMap} />;
}

function Single({ stage, startWithMap }: { stage: string; startWithMap: boolean }) {
  const state = useWorld(stage);
  const [map, setMap] = useState(startWithMap);
  const { world } = state;
  const talk = useEnd(world.said.length + (world.ask ? 1 : 0));
  return (
    <section className={map ? "cx cx-map" : "cx"} data-testid="context-talk">
      <div className="cx-col cx-talk">
        <div className="cx-head">
          <h2>Akra <span className="cx-dim">프로젝트 {PROJECT_COUNT}개</span></h2>
          <button type="button" aria-pressed={map} onClick={() => setMap(!map)} data-testid="context-map-toggle">{map ? "한 장 보기" : "구조 보기"}</button>
        </div>
        <div className="cx-scroll cx-said" ref={talk}>
          {!world.said.length && <p className="cx-dim">어느 프로젝트든 그냥 물어보세요. 고르거나 열 필요가 없습니다.</p>}
          {world.said.map((each, index) => <Line key={index} said={each} />)}
          <AskCard state={state} />
        </div>
        <Pour state={state} />
      </div>
      {map ? <Map world={world} /> : <Sheet state={state} />}
    </section>
  );
}

/** 구조 보기를 연 채로 시작한다. 따로 고르는 화면이 아니라 C 의 보기이다. 캡처가 두 모습을 함께 찍는다. */
export const WithMap = ({ stage }: VariantProps) => <OneTalk stage={stage} startWithMap />;
