// 답이 가리키는 이 PC 의 영상과 소리이다. 화면은 `file:` 을 읽지 못한다 (CSP). main 이 확인한 파일에만 `akra-media:` 주소를 주고,
// 그 주소의 바이트를 흘려 준다. 주소는 추측할 수 없고 앱을 닫으면 사라진다.
import { randomUUID } from "node:crypto";
import { createReadStream } from "node:fs";
import { Readable } from "node:stream";

import { isMedia } from "../shared/answerMedia";
import { resolveAnswerFile } from "./answerFile";

export const MEDIA_SCHEME = "akra-media";
const targets = new Map<string, string>();

export async function answerMediaUrl(folder: unknown, path: unknown): Promise<string> {
  if (typeof path !== "string" || !isMedia(path)) throw new Error("영상이나 소리가 아닙니다.");
  const { target, size } = await resolveAnswerFile(folder, path, null);
  if (size === null) throw new Error("영상이나 소리 파일이 아닙니다.");
  const id = [...targets].find(([, known]) => known === target)?.[0] ?? randomUUID();
  targets.set(id, target);
  return `${MEDIA_SCHEME}://${id}/`;
}

/** 재생기는 필요한 부분만 묻는다 (`Range`). 자리를 옮기려면 206 이 있어야 한다. 파일은 그 사이에 바뀔 수 있으므로 매번 확인한다. */
export async function serveAnswerMedia(request: Request): Promise<Response> {
  const target = targets.get(new URL(request.url).hostname);
  const size = target === undefined ? null : await resolveAnswerFile("", target, null).then((file) => file.size, () => null);
  if (target === undefined || size === null) return new Response(null, { status: 404 });
  const range = /^bytes=(\d+)-(\d*)$/.exec(request.headers.get("range") ?? "");
  const start = Number(range?.[1] ?? 0);
  const end = Math.min(range?.[2] ? Number(range[2]) : size - 1, size - 1);
  if (start > end) return new Response(null, { status: 416, headers: { "Content-Range": `bytes */${size}` } });
  const headers = { "Accept-Ranges": "bytes", "Cache-Control": "no-store", "Content-Length": String(end - start + 1), ...(range && { "Content-Range": `bytes ${start}-${end}/${size}` }) };
  return new Response(Readable.toWeb(createReadStream(target, { start, end })) as ReadableStream, { status: range ? 206 : 200, headers });
}
