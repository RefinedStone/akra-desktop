import { createHash } from "node:crypto";
import { createReadStream, createWriteStream } from "node:fs";
import { join } from "node:path";
import { Readable, Transform } from "node:stream";
import { pipeline } from "node:stream/promises";

/** A transfer may take any time while bytes arrive. This limits only the wait for the next bytes. */
const STALL_TIMEOUT_MS = 90_000;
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

async function fetchRelease(source: string, signal: AbortSignal): Promise<Readable> {
  let url = releaseUrl(source);
  for (let remaining = 5; remaining >= 0; remaining--) {
    const response = await fetch(url, { signal, credentials: "omit", redirect: "manual" });
    if (response.ok && response.body) return Readable.fromWeb(response.body);
    await response.body?.cancel();
    const location = response.headers.get("location");
    if (response.status < 300 || response.status >= 400 || !location) break;
    url = releaseUrl(new URL(location, url).href);
  }
  throw new Error("Tunnel runtime download failed");
}

export async function copyVerifiedRelease(receipt: { source: string; bytes: number; sha256: string }, base: string, output: string,
  watch: { signal?: AbortSignal; onBytes?(count: number): void } = {}): Promise<void> {
  let bytes = 0;
  const hash = createHash("sha256");
  const stalled = new AbortController();
  const timer = setTimeout(() => stalled.abort(new Error("Tunnel runtime download stalled")), STALL_TIMEOUT_MS);
  const verify = new Transform({ transform(chunk: Buffer, _encoding, done) {
    timer.refresh();
    bytes += chunk.length;
    if (bytes > receipt.bytes) return done(new ReleaseMismatch("Tunnel runtime archive is larger than expected"));
    hash.update(chunk);
    watch.onBytes?.(chunk.length);
    done(null, chunk);
  } });
  const signal = watch.signal ? AbortSignal.any([stalled.signal, watch.signal]) : stalled.signal;
  try {
    const input = archiveNamePattern.test(receipt.source)
      ? createReadStream(join(base, receipt.source))
      : await fetchRelease(receipt.source, signal);
    await pipeline(input, verify, createWriteStream(output, { flags: "wx", mode: 0o600 }), { signal });
  } finally {
    clearTimeout(timer);
  }
  if (bytes !== receipt.bytes || hash.digest("hex") !== receipt.sha256) throw new ReleaseMismatch("Tunnel runtime archive failed its integrity check");
}
