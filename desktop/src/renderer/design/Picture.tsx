// 대화의 그림이다. 작게 그리고, 누르면 창 크기로 본다. Esc 나 그림을 누르면 닫는다.
import { type ReactNode, useState } from "react";
import { createPortal } from "react-dom";

const THUMBNAIL_HEIGHT_PX = 320;

export interface PictureSize { width: number; height: number }

/** 창 크기로 보는 자리이다. 그림을 누르면 닫는다. 영상은 누르면 멈추므로 닫지 않는다. */
export function LargeView({ alt, path, onReveal, onClose, children }: {
  alt: string;
  path?: string | undefined;
  onReveal?: (() => void) | undefined;
  onClose(): void;
  children: ReactNode;
}) {
  return createPortal(
    <dialog className="picture-view" aria-label={alt} data-testid="picture-view" onClose={onClose}
      onClick={(event) => { if (event.target instanceof HTMLImageElement) event.currentTarget.close(); }}
      ref={(node) => { if (node && !node.open) node.showModal(); }}>
      {children}
      <footer>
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
  const [open, setOpen] = useState(false);
  const scale = size && Math.min(1, THUMBNAIL_HEIGHT_PX / size.height);
  return (
    <>
      <button type="button" className="picture" title="크게 보기" data-file={path} onClick={() => setOpen(true)} data-testid={testId}>
        <img src={url} alt={alt} style={size && { width: size.width * scale!, aspectRatio: `${size.width} / ${size.height}` }} />
      </button>
      {open && <LargeView alt={alt} path={path} onReveal={onReveal} onClose={() => setOpen(false)}><img src={url} alt={alt} /></LargeView>}
    </>
  );
}
