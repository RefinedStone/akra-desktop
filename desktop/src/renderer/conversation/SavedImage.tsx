// 기록에서 번호만 받은 그림이다 (`turnPages.ts`). 보는 자리에 가까워지면 읽고 멀어지면 놓는다: 한 턴에 수천 장일 수 있다.
import { createContext, type ReactNode, useContext, useEffect, useRef, useState } from "react";

import { Picture } from "../design/Picture";
import type { ThreadImageRef } from "../session/turnPages";

/** 그림을 읽는다. 읽을 수 없는 대화에서는 없다. */
export const ReadImageContext = createContext<((image: ThreadImageRef) => Promise<string>) | undefined>(undefined);

const NEAR_PX = 1500;
const EMPTY = "data:image/gif;base64,R0lGODlhAQABAAAAACH5BAEKAAEALAAAAAABAAEAAAICTAEAOw==";
const UNKNOWN_SIZE = { width: 320, height: 320 };

export function SavedImage({ image, path, onReveal, children }: {
  image: ThreadImageRef;
  path?: string | undefined;
  onReveal?: (() => void) | undefined;
  /** 그림을 읽지 못했을 때 보일 것이다. */
  children: ReactNode;
}) {
  const read = useContext(ReadImageContext);
  const place = useRef<HTMLDivElement>(null);
  const [url, setUrl] = useState<string | null>(null);
  const [failed, setFailed] = useState(!read);
  useEffect(() => {
    if (!read || !place.current) return;
    let asked = 0;
    const watch = new IntersectionObserver((changes) => {
      const now = ++asked;
      if (!changes.at(-1)!.isIntersecting) { setUrl(null); return; }
      read(image).then((next) => { if (now === asked) setUrl(next); }, () => { if (now === asked) setFailed(true); });
    }, { root: place.current.closest(".conversation"), rootMargin: `${NEAR_PX}px 0px` });
    watch.observe(place.current);
    return () => { asked = -1; watch.disconnect(); };
  }, [read, image.turnId, image.itemId]); // 다시 읽은 기록의 번호는 다른 객체이다.
  if (failed) return <>{children}</>;
  const size = image.width && image.height ? { width: image.width, height: image.height } : UNKNOWN_SIZE;
  return (
    <div ref={place} className={url ? undefined : "picture-waiting"}>
      <Picture url={url ?? EMPTY} alt="만든 그림" size={size} path={path} testId="generated-image" onReveal={onReveal} />
    </div>
  );
}
