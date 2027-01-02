import { constants } from "node:fs";
import { lstat, open, realpath } from "node:fs/promises";
import { isAbsolute, relative, sep } from "node:path";
import type { GitFileDiff } from "../shared/bridge";
import { t } from "../shared/i18n";
export const FILE_DIFF_LIMIT = 1 << 20;

function canonicalFileIsInsideRoot(root: string, target: string): boolean {
  const fromRoot = relative(root, target);
  return fromRoot !== "" && fromRoot !== ".." && !fromRoot.startsWith(".." + sep) && !isAbsolute(fromRoot);
}

/** 저장소 안의 보통 파일에서 앞의 `limit` 바이트를 읽는다. */
export async function readRegularFile(root: string, path: string, limit: number): Promise<Buffer> {
  // A lexical root check is insufficient: a symlink or junction can reach
  // outside the repository, including through an intermediate directory.
  const [canonicalRoot, info, canonicalTarget] = await Promise.all([
    realpath(root),
    lstat(path),
    realpath(path),
  ]);
  if (info.isSymbolicLink() || !info.isFile()) {
    throw new Error(t("main.notRegularFile"));
  }
  if (!canonicalFileIsInsideRoot(canonicalRoot, canonicalTarget)) {
    throw new Error(t("main.fileOutside"));
  }

  // Resolve the canonical path before opening and refuse final symlinks on
  // Unix. Check descriptor identity after opening to detect replacements.
  // Nonblocking open also prevents a regular-file-to-FIFO race from waiting for a writer.
  const flags = constants.O_RDONLY | (process.platform === "win32" ? 0 :
    (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0));
  const handle = await open(canonicalTarget, flags);
  try {
    const [opened, current, currentTarget] = await Promise.all([
      handle.stat(),
      lstat(path),
      realpath(path),
    ]);
    if (!opened.isFile() || current.isSymbolicLink() || !current.isFile() ||
      opened.dev !== info.dev || opened.ino !== info.ino ||
      current.dev !== info.dev || current.ino !== info.ino ||
      currentTarget !== canonicalTarget || !canonicalFileIsInsideRoot(canonicalRoot, currentTarget)) {
      throw new Error(t("main.pathChanged"));
    }
    const buffer = Buffer.alloc(Math.min(limit, opened.size + 1));
    let size = 0;
    for (let read = 1; read > 0 && size < buffer.length; size += read) {
      read = (await handle.read(buffer, size, buffer.length - size, size)).bytesRead;
    }
    return buffer.subarray(0, size);
  } finally {
    await handle.close();
  }
}

export async function readUntrackedFile(root: string, path: string): Promise<GitFileDiff> {
  const bytes = await readRegularFile(root, path, FILE_DIFF_LIMIT + 1);
  const content = bytes.subarray(0, FILE_DIFF_LIMIT);
  if (content.includes(0)) {
    return { kind: "binary" };
  }
  return { kind: "content", text: content.toString("utf8"), truncated: bytes.length > FILE_DIFF_LIMIT };
}
