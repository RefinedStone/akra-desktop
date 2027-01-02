import { createHash } from "node:crypto";
import { constants, type BigIntStats } from "node:fs";
import { lstat, open, readdir, realpath } from "node:fs/promises";
import { join, relative, resolve } from "node:path";
import { t } from "../shared/i18n";
import type { TunnelImageJob } from "../shared/tunnelMonitor";

const idPattern = /^[a-f0-9]{32}$/;
const formats = new Map([[".png", "image/png"], [".webp", "image/webp"], [".jpg", "image/jpeg"]]);
const maxResult = 32 * 1024 * 1024;

function unavailable() { return new Error(t("main.imageJobUnknown")); }

function sameObject(a: BigIntStats, b: BigIntStats) {
  return a.dev === b.dev && a.ino === b.ino;
}

function sameFile(a: BigIntStats, b: BigIntStats) {
  return b.isFile() && b.nlink === 1n && sameObject(a, b) && a.size === b.size &&
    a.ctimeNs === b.ctimeNs && a.mtimeNs === b.mtimeNs;
}

// Only read the worker's own fixed receipt and cached result. The saved output path is user supplied.
async function readLocalFile(root: string, id: string, name: string, limit: number) {
  if (!idPattern.test(id)) throw unavailable();
  const dir = join(root, id);
  const path = join(dir, name);
  const statPath = (p: string) => lstat(p, { bigint: true });
  const [rootBefore, dirBefore, before, canonical] = await Promise.all([
    statPath(root), statPath(dir), statPath(path), realpath(path),
  ]);
  if (!rootBefore.isDirectory() || !dirBefore.isDirectory() || relative(root, canonical) !== join(id, name) ||
      !before.isFile() || before.nlink !== 1n || before.size <= 0n || before.size > BigInt(limit)) throw unavailable();
  const flags = process.platform === "win32" ? constants.O_RDONLY : constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK;
  const file = await open(canonical, flags);
  try {
    const verifyBoundary = async () => {
      const [rootNow, dirNow, named, opened, target] = await Promise.all([
        statPath(root), statPath(dir), statPath(path), file.stat({ bigint: true }), realpath(path),
      ]);
      if (!rootNow.isDirectory() || !dirNow.isDirectory() || !sameObject(rootBefore, rootNow) || !sameObject(dirBefore, dirNow) ||
          relative(canonical, target) !== "" || !sameFile(before, named) || !sameFile(before, opened)) throw unavailable();
    };
    await verifyBoundary();
    const bytes = Buffer.alloc(Number(before.size));
    let offset = 0;
    while (offset < bytes.length) {
      const { bytesRead } = await file.read(bytes, offset, bytes.length - offset, offset);
      if (!bytesRead) throw unavailable();
      offset += bytesRead;
    }
    await verifyBoundary();
    return bytes;
  } finally { await file.close(); }
}

async function jobsRoot(home: string) {
  const expected = join(await realpath(resolve(home)), "jobs");
  if (relative(expected, await realpath(expected)) !== "") throw unavailable();
  return expected;
}

async function readJob(root: string, id: string) {
  const raw = JSON.parse((await readLocalFile(root, id, "job.json", 256 * 1024)).toString("utf8"));
  if (raw?.protocol !== "AKRA_BROWSER_IMAGE_V1" || raw.jobId !== id ||
      typeof raw.requestId !== "string" || !/^[a-zA-Z0-9_-]{8,80}$/.test(raw.requestId) ||
      typeof raw.state !== "string" || !/^[a-z_]{1,32}$/.test(raw.state) ||
      typeof raw.updatedAt !== "string" || !Number.isFinite(Date.parse(raw.updatedAt))) throw unavailable();
  const result = raw.result;
  const mime = formats.get(result?.extension);
  const preview = raw.downloadValidated === true && mime && result.mimeType === mime &&
    typeof result.sha256 === "string" && /^[a-f0-9]{64}$/.test(result.sha256)
    ? { name: "result" + result.extension, mime, sha256: result.sha256 } : null;
  const job: TunnelImageJob = { id, requestId: raw.requestId, state: raw.state,
    updatedAt: new Date(raw.updatedAt).toISOString(), hasPreview: preview !== null };
  return { job, preview };
}

export async function listTunnelImages(home: string) {
  const jobs: TunnelImageJob[] = [];
  let skipped = 0;
  let root: string;
  try { root = await jobsRoot(home); }
  catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return { jobs, skipped };
    throw unavailable();
  }
  for (const entry of await readdir(root, { withFileTypes: true })) {
    if (!entry.isDirectory() || !idPattern.test(entry.name)) continue;
    try { jobs.push((await readJob(root, entry.name)).job); }
    catch { skipped++; }
  }
  jobs.sort((a, b) => b.updatedAt.localeCompare(a.updatedAt) || a.id.localeCompare(b.id));
  return { jobs, skipped };
}

export async function previewTunnelImage(home: string, id: unknown) {
  if (typeof id !== "string" || !idPattern.test(id)) throw unavailable();
  const root = await jobsRoot(home);
  const { preview } = await readJob(root, id);
  if (!preview) throw unavailable();
  const bytes = await readLocalFile(root, id, preview.name, maxResult);
  if (createHash("sha256").update(bytes).digest("hex") !== preview.sha256) throw unavailable();
  return "data:" + preview.mime + ";base64," + bytes.toString("base64");
}
