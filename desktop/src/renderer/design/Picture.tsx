// 대화의 그림이다. 작게 그리고, 누르면 창 크기로 본다. Esc 나 그림을 누르면 닫고, 화살표 키로 같은 턴의 다음 그림을 본다.
import { type ReactNode, useRef, useState } from "react";
import { createPortal } from "react-dom";

import { Icon } from "./icons";

const THUMBNAIL_HEIGHT_PX = 320;

export interface PictureSize { width: number; height: number }

/** 같은 묶음(`data-picture-group`)에 그린 그림 가운데의 자리이다. */
interface Place { at: number; count: number; go(by: number): void }

/** 창 크기로 보는 자리이다. 그림을 누르면 닫는다. 영상은 누르면 멈추므로 닫지 않는다. */
export function LargeView({ alt, path, place, onReveal, onClose, children }: {
  alt: string;
  place?: Place | undefined;
  path?: string | undefined;
  onReveal?: (() => void) | undefined;
  onClose(): void;
  children: ReactNode;
}) {
  return createPortal(
    <dialog className="picture-view" aria-label={alt} data-testid="picture-view" onClose={onClose}
      onClick={(event) => { if (event.target instanceof HTMLImageElement) event.currentTarget.close(); }}
      onKeyDown={place && ((event) => { if (event.key === "ArrowLeft" || event.key === "ArrowRight") place.go(event.key === "ArrowLeft" ? -1 : 1); })}
      ref={(node) => { if (node && !node.open) node.showModal(); }}>
      {children}
      <footer>
        {place && place.count > 1 && <>
          <button type="button" className="icon-button" title="이전 그림 (←)" disabled={place.at === 0} onClick={() => place.go(-1)}><Icon name="chevronLeft" size={14} /></button>
          <output>{place.at + 1} / {place.count}</output>
          <button type="button" className="icon-button" title="다음 그림 (→)" disabled={place.at === place.count - 1} onClick={() => place.go(1)}><Icon name="chevronRight" size={14} /></button>
        </>}
        <span title={path}>{alt}</span>
        {onReveal && <button type="button" className="ghost" onClick={onReveal} data-testid="picture-reveal">파일 관리자에서 보기</button>}
        <button type="button" className="ghost" onClick={(event) => event.currentTarget.closest("dialog")?.close()} data-testid="picture-close">닫기</button>
      </footer>
    </dialog>, document.body);
}

export function Picture({ url, alt, size, path, onReveal, testId }: {
  url: string;
  alt: string;
  /** 알면 그리기 전에 자리를 잡는다. 스크롤하는 동안 아래 글이 밀리지 않는다. */
  size?: PictureSize | undefined;
  path?: string | undefined;
  onReveal?: (() => void) | undefined;
  testId: string;
}) {
  const [place, setPlace] = useState<Place | null>(null);
  const thumbnail = useRef<HTMLButtonElement>(null);
  const view = () => {
    const around = thumbnail.current!.closest("[data-picture-group]");
    // 턴 안에 펼친 그림 모음은 다른 묶음이다.
    const group = [...around?.querySelectorAll<HTMLButtonElement>("button.picture") ?? []].filter((each) => each.closest("[data-picture-group]") === around);
    const at = group.indexOf(thumbnail.current!);
    setPlace({ at, count: group.length, go: (by) => {
      const next = group[at + by];
      if (!next) return;
      setPlace(null);
      next.scrollIntoView({ block: "nearest" });
      next.click();
    } });
  };
  const scale = size && Math.min(1, THUMBNAIL_HEIGHT_PX / size.height);
  return (
    <>
      <button ref={thumbnail} type="button" className="picture" title="크게 보기" data-file={path} onClick={view} data-testid={testId}>
        <img src={url} alt={alt} style={size && { width: size.width * scale!, aspectRatio: `${size.width} / ${size.height}` }} />
      </button>
      {place && <LargeView alt={alt} path={path} place={place} onReveal={onReveal} onClose={() => { setPlace(null); thumbnail.current?.focus(); }}><img src={url} alt={alt} /></LargeView>}
    </>
  );
}
