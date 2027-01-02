// 답이 가리키는 이 PC 의 영상과 소리이다. 화면은 `file:` 을 읽지 못한다 (CSP). main 이 확인한 파일에만 `akra-media:` 주소를 주고,
// 그 주소의 바이트를 흘려 준다. 주소는 추측할 수 없고 앱을 닫으면 사라진다.
import { randomUUID } from "node:crypto";
import { createReadStream } from "node:fs";
import { Readable } from "node:stream";

import { isMedia } from "../shared/answerMedia";
import { t } from "../shared/i18n";
import { resolveAnswerFile } from "./answerFile";

export const MEDIA_SCHEME = "akra-media";
/** 다시 확인할 때 처음과 같은 범위를 쓴다: 네트워크(WSL 등)에 있는 작업 폴더의 상대 경로는 되고, 절대 경로는 안 된다. */
const known = new Map<string, { folder: unknown; path: string }>();

export async function answerMediaUrl(folder: unknown, path: unknown): Promise<string> {
  if (typeof path !== "string" || !isMedia(path)) throw new Error(t("main.notMedia"));
  const { size } = await resolveAnswerFile(folder, path, null);
  if (size === null) throw new Error(t("main.notMediaFile"));
  const id = [...known].find(([, file]) => file.folder === folder && file.path === path)?.[0] ?? randomUUID();
  known.set(id, { folder, path });
  return `${MEDIA_SCHEME}://${id}/`;
}

/** 재생기는 필요한 부분만 묻는다 (`Range`). 자리를 옮기려면 206 이 있어야 한다. 파일은 그 사이에 바뀔 수 있으므로 매번 확인한다. */
export async function serveAnswerMedia(request: Request): Promise<Response> {
  const asked = known.get(new URL(request.url).hostname);
  const file = asked && await resolveAnswerFile(asked.folder, asked.path, null).catch(() => undefined);
  if (!file || file.size === null) return new Response(null, { status: 404 });
  const { target, size } = file;
  const range = /^bytes=(\d+)-(\d*)$/.exec(request.headers.get("range") ?? "");
  const start = Number(range?.[1] ?? 0);
  const end = Math.min(range?.[2] ? Number(range[2]) : size - 1, size - 1);
  if (start > end) return new Response(null, { status: 416, headers: { "Content-Range": `bytes */${size}` } });
  const headers = { "Accept-Ranges": "bytes", "Cache-Control": "no-store", "Content-Length": String(end - start + 1), ...(range && { "Content-Range": `bytes ${start}-${end}/${size}` }) };
  return new Response(Readable.toWeb(createReadStream(target, { start, end })) as ReadableStream, { status: range ? 206 : 200, headers });
}
