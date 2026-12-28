import { createHash } from "node:crypto";
import { lstat, readFile, realpath } from "node:fs/promises";
import { relative } from "node:path";

import type { GitActionResult } from "../shared/bridge";
import { isConflictStatus } from "../shared/gitChange";
import type { GitHunkAction, GitHunkDiff } from "../shared/gitHunks";
import { t } from "../shared/i18n";
import { anyContentFilter, failureMessage, isOutsideRoot, parsePorcelainStatus, repositoryFile, runGit } from "./gitStatus";

const DIFF_LIMIT = 1 << 20;
const STALE_MESSAGE = t("main.changeStale");

/** Only plans created in main can be executed. The renderer never supplies a patch. */
export interface GitHunkPlan {
  readonly path: string;
  readonly action: GitHunkAction;
}

interface HunkSnapshot {
  root: string;
  path: string;
  fingerprint: string;
  header: string;
  hunks: GitHunkDiff["hunks"];
  worktreeEol: "lf" | "crlf" | "mixed" | null;
  attributeEol: string;
}

const plans = new WeakMap<GitHunkPlan, { snapshot: HunkSnapshot; hunkId: string }>();

function digest(value: string): string {
  return createHash("sha256").update(value).digest("hex");
}

async function snapshot(cwdInput: unknown, pathInput: unknown): Promise<HunkSnapshot> {
  if (typeof pathInput !== "string" || /[\0\r\n]/.test(pathInput)) {
    throw new Error(t("main.filePathInvalid"));
  }
  const file = await repositoryFile(cwdInput, pathInput);
  const status = await runGit(file.root, ["status", "--porcelain=v1", "-z", "--untracked-files=normal"], 4 << 20);
  if (status.code !== 0 || status.truncated) throw new Error(failureMessage(status, t("main.fileStatusPartly")));
  const change = parsePorcelainStatus(status.stdout).files.find((entry) => entry.path === file.relativePath);
  if (!change) throw new Error(t("main.nothingUnstaged"));
  if (isConflictStatus(change.status)) throw new Error(t("main.fileConflict"));
  if (change.untracked || change.directory) throw new Error(t("main.untrackedWhole"));
  if (/[RC]/.test(change.status)) throw new Error(t("main.renamedWhole"));
  if (await anyContentFilter(file.root, [file.relativePath])) throw new Error(t("main.filterFile"));

  const index = await runGit(file.root, ["ls-files", "--stage", "-z", "--", file.pathspec], 4096);
  if (index.code !== 0 || index.truncated || !/^100(644|755) [a-f0-9]+ 0\t[^\0]+\0$/.test(index.stdout)) {
    throw new Error(t("main.trackedOnly"));
  }
  const info = await lstat(file.target).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return null;
    throw error;
  });
  if (info && !info.isFile()) throw new Error(t("main.partLink"));
  if (info && info.size > DIFF_LIMIT) throw new Error(t("main.partTooLarge"));
  // A regular file may still be reached through a symlinked parent directory.
  if (info) {
    const canonicalRoot = await realpath(file.root);
    const fromRoot = relative(canonicalRoot, await realpath(file.target));
    if (isOutsideRoot(fromRoot)) throw new Error(t("main.outsideFolder"));
  }
  const diff = await runGit(file.root, [
    "-c", "diff.algorithm=myers", "-c", "diff.indentHeuristic=false",
    "diff", "--no-color", "--no-ext-diff", "--no-textconv", "--no-renames", "--no-relative",
    "--src-prefix=a/", "--dst-prefix=b/", "--unified=3", "--inter-hunk-context=0", "--", file.pathspec,
  ], DIFF_LIMIT);
  if (diff.code !== 0 || diff.truncated || diff.timedOut) throw new Error(failureMessage(diff, t("main.partUnreadable")));
  if (/^(Binary files |GIT binary patch|old mode |new mode )/m.test(diff.stdout)) {
    throw new Error(t("main.partBinary"));
  }
  // `runGit` 은 출력을 UTF-8 문자열로 바꾼다. UTF-8 이 아닌 바이트는 U+FFFD 가 되고, 그 문자열로 만든 패치를 적용하면
  // 파일 내용이 깨진다. shortcut: U+FFFD 가 보이면 거절한다. 그 글자를 실제로 쓰는 UTF-8 파일도 거절된다. 필요하면 패치를
  // 바이트로 보관한다.
  if (diff.stdout.includes("\uFFFD")) {
    throw new Error(t("main.partEncoding"));
  }
  const starts = [...diff.stdout.matchAll(/^@@ -\d+(?:,\d+)? \+\d+(?:,\d+)? @@.*\n/gm)].map((match) => match.index);
  if (starts.length === 0) throw new Error(t("main.noTextChange"));
  const content = info ? await readFile(file.target) : null;
  const text = content?.toString("utf8") ?? "";
  const crlf = text.includes("\r\n");
  const lf = /(?<!\r)\n/.test(text);
  const worktreeEol = crlf ? (lf ? "mixed" : "crlf") : (lf ? "lf" : null);
  const attribute = await runGit(file.root, ["check-attr", "-z", "eol", "--", file.relativePath], 4096);
  if (attribute.code !== 0 || attribute.truncated) throw new Error(t("main.eolUnreadable"));
  const attributeEol = attribute.stdout.split("\0")[2] ?? "unspecified";
  const fingerprint = digest(JSON.stringify([file.relativePath, index.stdout, diff.stdout, content?.toString("base64"), attributeEol]));
  return {
    root: file.root,
    path: file.relativePath,
    fingerprint,
    worktreeEol,
    attributeEol,
    header: diff.stdout.slice(0, starts[0]),
    hunks: starts.map((start, position) => ({
      id: digest(`${fingerprint}:${position}`),
      text: diff.stdout.slice(start, starts[position + 1] ?? diff.stdout.length),
    })),
  };
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export async function readGitHunks(cwdInput: unknown, pathInput: unknown): Promise<GitHunkDiff> {
  try {
    return { hunks: (await snapshot(cwdInput, pathInput)).hunks, message: null };
  } catch (error) {
    return { hunks: [], message: message(error) };
  }
}

export async function planGitHunkAction(
  cwdInput: unknown, action: unknown, pathInput: unknown, hunkId: unknown,
): Promise<{ ok: true; plan: GitHunkPlan } | { ok: false; message: string }> {
  try {
    if (action !== "stage" && action !== "discard") throw new Error(t("main.partActionInvalid"));
    if (typeof hunkId !== "string" || !/^[a-f0-9]{64}$/.test(hunkId)) throw new Error(t("main.partIdInvalid"));
    const current = await snapshot(cwdInput, pathInput);
    if (!current.hunks.some((hunk) => hunk.id === hunkId)) throw new Error(STALE_MESSAGE);
    if (action === "discard" && (current.worktreeEol === "mixed" ||
      (current.worktreeEol && ["lf", "crlf"].includes(current.attributeEol) && current.attributeEol !== current.worktreeEol))) {
      throw new Error(t("main.partEol"));
    }
    const plan: GitHunkPlan = Object.freeze({ path: current.path, action });
    plans.set(plan, { snapshot: current, hunkId });
    return { ok: true, plan };
  } catch (error) {
    return { ok: false, message: message(error) };
  }
}

export async function executeGitHunkPlan(plan: GitHunkPlan): Promise<GitActionResult> {
  const saved = plans.get(plan);
  if (!saved) return { ok: false, message: t("main.partPlanInvalid") };
  plans.delete(plan);
  try {
    const current = await snapshot(saved.snapshot.root, saved.snapshot.path);
    if (current.fingerprint !== saved.snapshot.fingerprint) return { ok: false, message: STALE_MESSAGE };
    const hunk = current.hunks.find((entry) => entry.id === saved.hunkId);
    if (!hunk) return { ok: false, message: STALE_MESSAGE };
    const result = await runGit(current.root, [
      ...(plan.action === "discard" && current.worktreeEol ? ["-c", `core.autocrlf=${current.worktreeEol === "crlf"}`, "-c", `core.eol=${current.worktreeEol}`] : []),
      "apply", "--whitespace=nowarn", ...(plan.action === "stage" ? ["--cached"] : ["--reverse"]), "-",
    ], 4096, { stdin: current.header + hunk.text });
    return result.code === 0 && !result.timedOut && !result.truncated
      ? { ok: true }
      : { ok: false, message: failureMessage(result, t("main.partApplyFailed")) };
  } catch (error) {
    return { ok: false, message: message(error) };
  }
}
