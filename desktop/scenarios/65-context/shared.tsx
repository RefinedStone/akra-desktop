// plan 65 시안의 부품이다: 흐르는 시간, 쏟아내는 입력칸, 맥락의 조각, 봇. 값은 `core.ts` 에서 온다.
import { useEffect, useRef, useState, type FormEvent } from "react";

import { botName, choose, nameOf, nextLine, say, tick, tokens, worldAt, type Bot, type ChoiceId, type Piece, type ProjectId, type Said, type World } from "./core";
import "./context.css";

/** 단계의 값에서 시작한다. 사람이 말하거나 "이어서 보기" 를 누르면 시간이 흐른다. 그 전에는 멈춰 있다: 그림이 늘 같다. */
export function useWorld(stage: string) {
  const [world, setWorld] = useState<World>(() => worldAt(stage));
  const [live, setLive] = useState(false);
  useEffect(() => {
    if (!live) return;
    const timer = setInterval(() => setWorld(tick), 1000);
    return () => clearInterval(timer);
  }, [live]);
  const send = (text: string) => { setWorld((before) => say(before, text)); setLive(true); };
  const pick = (id: ChoiceId) => { setWorld((before) => choose(before, id)); setLive(true); };
  const look = (focus: ProjectId) => setWorld((before) => ({ ...before, focus }));
  return { world, live, send, pick, look, resume: () => setLive(true) };
}
export type Live = ReturnType<typeof useWorld>;

export function Pour({ state: { world, live, send, resume } }: { state: Live }) {
  const suggestion = nextLine(world);
  const [typed, setTyped] = useState<string | null>(null);
  const value = typed ?? suggestion ?? "";
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!value.trim()) return;
    send(value.trim());
    setTyped(null);
  };
  return (
    <form className="cx-pour" onSubmit={submit}>
      <div className="cx-line">
        <input className="cx-input" value={value} onChange={(event) => setTyped(event.target.value)} aria-label="Akra 에게 말하기" placeholder="아무 프로젝트나 물어보세요" data-testid="context-input"
          onKeyDown={(event) => { if (event.key === "Enter" && event.nativeEvent.isComposing) event.preventDefault(); }} />
        <button type="submit" className="primary" disabled={!value.trim()} data-testid="context-send">말하기</button>
      </div>
      <div className="cx-line cx-small">
        <span className="cx-grow">{world.ask ? "위에서 고르거나 다른 말을 해도 됩니다." : suggestion ? "엔터를 계속 눌러 보세요. 봇을 기다리지 않습니다." : "직접 물어보세요. 예: 결제가 끊기면 어떻게 돼?"}</span>
        {!live && world.bots.length > 0 && <button type="button" onClick={resume} data-testid="context-resume">이어서 보기</button>}
      </div>
    </form>
  );
}

export function PieceRow({ piece, showProject }: { piece: Piece; showProject?: boolean }) {
  return (
    <li className="cx-piece" data-new={piece.at !== undefined || undefined} key={piece.text}>
      <span className="cx-kind">{piece.kind}</span>
      <span className="cx-grow">{showProject && <b>{nameOf(piece.project)} </b>}{piece.text}<span className="cx-dim"> · {piece.from}{piece.old && " · 다시 봐야 함"}</span></span>
    </li>
  );
}

/** 말 하나이다. Akra 의 답은 읽은 조각을 열어 볼 수 있다. */
export function Line({ said }: { said: Said }) {
  const pieces = said.used ?? [];
  if (said.who === "me") return <p className="cx-me">{said.text}</p>;
  return (
    <div className="cx-akra">
      {said.tag && <b>{said.tag}</b>}
      <p>{said.text}</p>
      {pieces.length > 0 && (
        <details>
          <summary>{[...new Set(pieces.map((each) => nameOf(each.project)))].join("와 ")} 맥락 {pieces.length}조각 · 약 {tokens(pieces)}토큰</summary>
          <ul>{pieces.map((each) => <PieceRow key={each.id} piece={each} showProject />)}</ul>
        </details>
      )}
    </div>
  );
}

const DOING: Record<Bot["state"], string> = { working: "", checking: "Akra 가 확인 중", returned: "맥락에 돌려주고 사라짐", abandoned: "멈췄는지 모름. 결과가 와도 버림" };

export function BotCard({ bot }: { bot: Bot }) {
  return (
    <li className="cx-bot" data-state={bot.state} data-testid={`context-bot-${bot.id}`}>
      <div className="cx-line"><strong className="cx-grow">{botName(bot)}</strong><span className="cx-engine">{bot.engine}</span></div>
      <p>{bot.what}{DOING[bot.state] && <span className="cx-dim"> · {DOING[bot.state]}</span>}</p>
      {bot.state !== "abandoned" && <span className="cx-meter" aria-hidden="true"><span style={{ width: `${bot.state === "working" ? Math.round(((bot.total - bot.left) / bot.total) * 100) : 100}%` }} /></span>}
      <ul className="cx-lent" aria-label="빌린 맥락">
        {bot.borrowed.map((each) => (
          <li key={each.id} data-other={each.project !== bot.project || undefined} title={each.text}>{each.project !== bot.project && <b>{nameOf(each.project)}에서 빌림 </b>}{each.text}</li>
        ))}
      </ul>
    </li>
  );
}

/** 사람만 정할 수 있는 것이다. 답하지 않아도 입력칸은 열려 있다. */
export function AskCard({ state: { world, pick } }: { state: Live }) {
  if (!world.ask) return null;
  return (
    <div className="cx-ask" data-testid="context-ask">
      <p>{world.ask.text}</p>
      <div className="cx-line">{world.ask.options.map((each) => <button key={each.id} type="button" onClick={() => pick(each.id)} data-testid={`context-pick-${each.id}`}>{each.label}</button>)}</div>
    </div>
  );
}

/** 새 말이 오면 끝으로 내린다. */
export function useEnd(length: number) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => { box.current?.scrollTo({ top: box.current.scrollHeight }); }, [length]);
  return box;
}
