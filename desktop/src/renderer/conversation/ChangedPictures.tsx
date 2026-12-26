import { type ReactNode, useEffect, useState } from "react";

import type { GitPicture, GitPictures } from "../../shared/bridge";
import { measurePicture, Picture, type PictureSize } from "../design/Picture";

/** 앞뒤를 읽어 보일 수 있는 그림이다. SVG 는 글로 비교한다. */
export const isPicturePath = (path: string): boolean => /\.(png|jpe?g|gif|webp)$/i.test(path);

const UNREADABLE = "그림을 읽지 못했습니다. 20 MB 를 넘거나 LFS 로 둔 파일일 수 있습니다.";

type Side = { url: string; size: PictureSize } | Extract<GitPicture, { missing: string }>;

async function measured(picture: GitPicture): Promise<Side> {
  if ("missing" in picture) return picture;
  return measurePicture(picture.url).then((size) => ({ url: picture.url, size }), () => ({ missing: "unreadable" as const }));
}

/** 바뀐 그림의 앞과 뒤이다. 크게 보면 ← → 로 같은 자리에서 번갈아 본다. 한 번만 읽는다. 바뀔 수 있는 diff 는 `key` 로 새로 만든다. */
export function ChangedPictures({ path, read, children }: {
  path: string; read(): Promise<GitPictures>;
  /** 둘 다 보일 수 없을 때 보일 것이다. */ children: ReactNode;
}) {
  const [sides, setSides] = useState<{ before: Side; after: Side } | "failed" | null>(null);
  useEffect(() => {
    let live = true;
    read()
      .then(async ({ before, after }) => ({ before: await measured(before), after: await measured(after) }))
      .then((next) => { if (live) setSides(next); }, () => { if (live) setSides("failed"); });
    return () => { live = false; };
  }, []);
  if (sides === null) return <p className="muted diff-hint">그림을 읽는 중…</p>;
  if (sides === "failed") return <>{children}</>;
  const { before, after } = sides, name = path.slice(path.lastIndexOf("/") + 1);
  const absent = (side: Side) => "missing" in side && side.missing === "absent";
  if ("missing" in before && "missing" in after) return absent(before) && absent(after) ? <>{children}</> : <p className="muted diff-hint">{UNREADABLE}</p>;
  const shown = [
    { side: before, label: absent(after) ? "지운 그림" : "앞" },
    { side: after, label: absent(before) ? "새 그림" : "뒤" },
  ].filter(({ side }) => !absent(side));
  return <div className="changed-pictures" data-picture-group data-testid="changed-pictures">
    {shown.map(({ side, label }) => <figure key={label}>
      <figcaption>{label}{"url" in side && <span className="muted"> · {side.size.width}×{side.size.height}</span>}</figcaption>
      {"url" in side ? <Picture url={side.url} size={side.size} alt={`${label} · ${name}`} path={path} testId="changed-picture" />
        : <p className="muted">{UNREADABLE}</p>}
    </figure>)}
  </div>;
}
