// 대화의 그림이다. 작게 그리고, 누르면 창 크기로 본다. 창에 맞추느라 줄인 그림을 누르면 그 자리를 실제 크기로 본다.
// Esc 나 바깥을 누르면 닫고, 화살표 키로 같은 턴의 다음 그림을 본다.
import { type MouseEvent as ReactMouseEvent, type ReactNode, useEffect, useRef, useState } from "react";
import { createPortal, flushSync } from "react-dom";

import { t } from "../../shared/i18n";
import { Icon } from "./icons";

const THUMBNAIL_HEIGHT_PX = 320;

export interface PictureSize { width: number; height: number }

export async function measurePicture(url: string): Promise<PictureSize> {
  const image = new Image();
  image.src = url;
  await image.decode();
  return { width: image.naturalWidth, height: image.naturalHeight };
}

/** 같은 묶음에 그린 그림 가운데의 자리이다. */
interface Place { at: number; count: number }

const GROUP = "[data-picture-group]";

/** 같은 묶음에 지금 그린 그림이다. 턴 안에 펼친 그림 모음은 다른 묶음이다. */
function picturesAround(thumbnail: Element): HTMLButtonElement[] {
  const around = thumbnail.closest(GROUP);
  return [...around?.querySelectorAll<HTMLButtonElement>("button.picture") ?? []].filter((each) => each.closest(GROUP) === around);
}

/** 창 크기로 보는 자리이다. 줄이지 않은 그림을 누르면 닫는다. 영상은 누르면 멈추므로 닫지 않는다. */
export function LargeView({ alt, path, place, onStep, onReveal, onClose, children }: {
  alt: string;
  place?: Place | undefined;
  onStep?: ((by: 1 | -1) => void) | undefined;
  path?: string | undefined;
  onReveal?: (() => void) | undefined;
  onClose(): void;
  children: ReactNode;
}) {
  const area = useRef<HTMLDivElement>(null);
  const [actual, setActual] = useState(false);
  /** 창에 맞추느라 줄인 그림이다. 실제 크기로 보는 동안에는 그대로 둔다. */
  const [reduced, setReduced] = useState(false);
  useEffect(() => {
    const image = area.current?.querySelector("img");
    if (!image || actual) return;
    const observer = new ResizeObserver(() => setReduced(image.naturalWidth > image.clientWidth + 1));
    observer.observe(image);
    return () => observer.disconnect();
  }, [actual]);
  /** `x` 와 `y` 는 그림에서 가운데에 둘 자리이다 (0–1). */
  const resize = (x: number, y: number) => {
    flushSync(() => setActual(!actual));
    const box = area.current!;
    box.scrollTo(x * box.scrollWidth - box.clientWidth / 2, y * box.scrollHeight - box.clientHeight / 2);
    // 화살표 키로 스크롤한다.
    if (!actual) box.focus();
  };
  const press = ({ target, currentTarget, nativeEvent }: ReactMouseEvent<HTMLDialogElement>) => {
    if (reduced && target instanceof HTMLImageElement) resize(nativeEvent.offsetX / target.clientWidth, nativeEvent.offsetY / target.clientHeight);
    else if (target === currentTarget || target instanceof HTMLImageElement) currentTarget.close();
  };
  return createPortal(
    <dialog className="picture-view" aria-label={alt} data-testid="picture-view" onClose={onClose} onClick={press}
      onKeyDown={(event) => { if (!actual && (event.key === "ArrowLeft" || event.key === "ArrowRight")) onStep?.(event.key === "ArrowLeft" ? -1 : 1); }}
      ref={(node) => { if (node && !node.open) node.showModal(); }}>
      <div ref={area} className={`picture-area${reduced ? " reduced" : ""}${actual ? " actual" : ""}`}>{children}</div>
      <footer>
        {place && place.count > 1 && <>
          <button type="button" className="icon-button" title={t("design.previousPicture")} disabled={place.at === 0} onClick={() => onStep?.(-1)}><Icon name="chevronLeft" size={14} /></button>
          <output>{place.at + 1} / {place.count}</output>
          <button type="button" className="icon-button" title={t("design.nextPicture")} disabled={place.at === place.count - 1} onClick={() => onStep?.(1)}><Icon name="chevronRight" size={14} /></button>
        </>}
        <span title={path}>{alt}</span>
        {reduced && <button type="button" className="ghost" onClick={() => resize(0, 0)} data-testid="picture-size">{actual ? t("design.fitWindow") : t("design.actualSize")}</button>}
        {onReveal && <button type="button" className="ghost" onClick={onReveal} data-testid="picture-reveal">{t("common.showInFileManager")}</button>}
        <button type="button" className="ghost" onClick={(event) => event.currentTarget.closest("dialog")?.close()} data-testid="picture-close">{t("common.close")}</button>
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
    const group = picturesAround(thumbnail.current!);
    const next = { at: group.indexOf(thumbnail.current!), count: group.length };
    setPlace((now) => now?.at === next.at && now.count === next.count ? now : next);
  };
  const step = (by: 1 | -1) => {
    const group = picturesAround(thumbnail.current!);
    const next = group[group.indexOf(thumbnail.current!) + by];
    if (!next) return;
    setPlace(null);
    next.scrollIntoView({ block: "nearest" });
    next.click();
  };
  const open = place !== null;
  // 그림은 하나씩 늦게 온다. 먼저 온 것을 크게 보는 동안에 온 그림으로도 넘어간다.
  useEffect(() => {
    const around = thumbnail.current?.closest(GROUP);
    if (!open || !around) return;
    const observer = new MutationObserver(view);
    observer.observe(around, { childList: true, subtree: true });
    return () => observer.disconnect();
  }, [open]);
  const scale = size && Math.min(1, THUMBNAIL_HEIGHT_PX / size.height);
  return (
    <>
      <button ref={thumbnail} type="button" className="picture" title={t("design.enlarge")} data-file={path} onClick={view} data-testid={testId}>
        <img src={url} alt={alt} style={size && { width: size.width * scale!, aspectRatio: `${size.width} / ${size.height}` }} />
      </button>
      {place && <LargeView alt={alt} path={path} place={place} onStep={step} onReveal={onReveal} onClose={() => { setPlace(null); thumbnail.current?.focus(); }}><img src={url} alt={alt} /></LargeView>}
    </>
  );
}
