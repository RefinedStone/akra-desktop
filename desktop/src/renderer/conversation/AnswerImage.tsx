// 답에 있는 이 PC 의 그림이다 (`![결과](C:/…/result.png)`). main 이 파일을 확인하고 읽어 준다.
import { type ReactNode, useEffect, useState } from "react";

import { Picture, type PictureSize } from "../design/Picture";
import type { AnswerFiles } from "./answerFile";

interface LoadedImage extends PictureSize { url: string }

/** 대화는 보이는 턴만 그린다. 다시 그릴 때 자리가 바로 잡히도록 마지막에 본 그림을 둔다. */
const loaded = new Map<string, LoadedImage>();
const LOADED_LIMIT_CHARS = 60_000_000;

async function loadImage(key: string, read: () => Promise<string>): Promise<LoadedImage> {
  const url = await read();
  const known = loaded.get(key);
  if (known?.url === url) return known;
  const image = new Image();
  image.src = url;
  await image.decode();
  const next = { url, width: image.naturalWidth, height: image.naturalHeight };
  loaded.delete(key);
  loaded.set(key, next);
  let total = 0;
  for (const [each, { url: kept }] of [...loaded].reverse()) {
    total += kept.length;
    if (total > LOADED_LIMIT_CHARS) loaded.delete(each);
  }
  return next;
}

export function AnswerImage({ folder, files, revision, path, alt, children }: {
  folder: string;
  files: AnswerFiles;
  /** 바뀌면 다시 읽는다. */
  revision?: unknown;
  path: string;
  alt: string;
  /** 그림을 읽지 못했을 때 보일 것이다. */
  children: ReactNode;
}) {
  const key = `${folder}\n${path}`;
  const [image, setImage] = useState<LoadedImage | "failed" | null>(() => loaded.get(key) ?? null);
  useEffect(() => {
    let current = true;
    // 같은 이름으로 다시 만든 그림일 수 있으므로 본 그림도 다시 읽는다.
    loadImage(key, () => files.readImage(folder, path)).then(
      (next) => { if (current) setImage(next); },
      () => { if (current) setImage("failed"); },
    );
    return () => { current = false; };
  }, [key, folder, files, revision, path]);
  if (image === "failed") return <>{children}</>;
  if (!image) return <span className="picture-loading muted">{alt}</span>;
  return <Picture url={image.url} alt={alt} size={image} path={path} onReveal={() => files.open(folder, { path, line: null })} testId="answer-image" />;
}
