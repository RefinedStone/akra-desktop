import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { open } from "node:fs/promises";
import { join } from "node:path";
import { Readable } from "node:stream";
import { setTimeout as wait } from "node:timers/promises";

/**
 * A transfer may take any time while bytes arrive. `stallMs` limits only the wait for the next bytes.
 * Each of `retryWaitsMs` is the wait before one more attempt that continues from the received bytes.
 */
export interface DownloadPace { readonly stallMs: number; readonly retryWaitsMs: readonly number[] }
const ONE_ATTEMPT: DownloadPace = { stallMs: 90_000, retryWaitsMs: [] };
/** The server cannot answer now. A later attempt can succeed. */
class ReleaseUnavailable extends Error {}
/** The received bytes are not the pinned bytes. */
export class ReleaseMismatch extends Error {}

export const archiveNamePattern = /^[a-z0-9][a-z0-9.-]*\.tar\.gz$/i;

export function releaseUrl(source: string): URL {
  const url = URL.parse(source);
  if (!url || url.protocol !== "https:" || url.username || url.password || url.hash) {
    throw new Error("Invalid Tunnel release source");
  }
  return url;
}

/** `resumed` is false when the server sends the file from its first byte. */
async function fetchRelease(source: string, received: number, signal: AbortSignal): Promise<{ body: Readable; resumed: boolean }> {
  let url = releaseUrl(source);
  let unavailable = false;
  for (let remaining = 5; remaining >= 0; remaining--) {
    const response = await fetch(url, { signal, credentials: "omit", redirect: "manual", ...(received > 0 && { headers: { range: `bytes=${received}-` } }) });
    const resumed = response.status === 206;
    if (response.ok && response.body && (!resumed || response.headers.get("content-range")?.startsWith(`bytes ${received}-`))) return { body: Readable.fromWeb(response.body, { signal }), resumed };
    await response.body?.cancel();
    // The server cannot continue from there.
    if (received > 0 && (resumed || response.status === 416)) return fetchRelease(source, 0, signal);
    unavailable = response.status === 429 || response.status >= 500;
    const location = response.headers.get("location");
    if (response.status < 300 || response.status >= 400 || !location) break;
    url = releaseUrl(new URL(location, url).href);
  }
  throw new (unavailable ? ReleaseUnavailable : Error)("Tunnel runtime download failed");
}

export async function copyVerifiedRelease(receipt: { source: string; bytes: number; sha256: string }, base: string, output: string,
  watch: { signal?: AbortSignal; pace?: DownloadPace; onBytes?(received: number): void } = {}): Promise<void> {
  const { stallMs, retryWaitsMs } = watch.pace ?? ONE_ATTEMPT;
  let bytes = 0;
  let hash = createHash("sha256");
  const file = await open(output, "wx", 0o600);
  try {
    for (let attempt = 0; ; attempt++) {
      const stalled = new AbortController();
      const timer = setTimeout(() => stalled.abort(new Error("Tunnel runtime download stalled")), stallMs);
      const signal = watch.signal ? AbortSignal.any([stalled.signal, watch.signal]) : stalled.signal;
      try {
        const { body, resumed } = archiveNamePattern.test(receipt.source)
          ? { body: createReadStream(join(base, receipt.source)), resumed: false }
          : await fetchRelease(receipt.source, bytes, signal);
        if (bytes > 0 && !resumed) {
          await file.truncate(0);
          bytes = 0;
          hash = createHash("sha256");
        }
        for await (const chunk of body as AsyncIterable<Buffer>) {
          timer.refresh();
          if (bytes + chunk.length > receipt.bytes) throw new ReleaseMismatch("Tunnel runtime archive is larger than expected");
          for (let sent = 0; sent < chunk.length;) sent += (await file.write(chunk, sent, chunk.length - sent, bytes + sent)).bytesWritten;
          hash.update(chunk);
          bytes += chunk.length;
          watch.onBytes?.(bytes);
        }
        break;
      } catch (error) {
        // Every byte arrived before the connection failed. The hash decides.
        if (bytes === receipt.bytes && !(error instanceof ReleaseMismatch)) break;
        const interrupted = stalled.signal.aborted || error instanceof TypeError || error instanceof ReleaseUnavailable;
        const pause = retryWaitsMs[attempt];
        if (watch.signal?.aborted || !interrupted || pause === undefined) throw error;
        console.warn("[akra] release download interrupted", { received: bytes, attempt: attempt + 1 }, error);
        await wait(pause, undefined, { signal: watch.signal });
      } finally {
        clearTimeout(timer);
      }
    }
  } finally {
    await file.close();
  }
  if (bytes !== receipt.bytes || hash.digest("hex") !== receipt.sha256) throw new ReleaseMismatch("Tunnel runtime archive failed its integrity check");
}
