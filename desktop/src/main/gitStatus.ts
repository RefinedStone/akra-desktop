// 스레드 cwd 의 작업 트리 상태를 main 에서 git 으로 읽는다 (R1). 파일 하나의 스테이지, 스테이지 취소, 되돌리기도 한다 (R10).
// 공식 `gitDiffToRemote` 는 쓰지 않는다. untracked 파일까지 한 번에 diff 로 만들어서, 큰 파일(실측 1.3~3.9 GB)이
// 있는 폴더에서는 응답이 접속 한도를 넘고 Gateway 세션 전체가 끊겼다 (2026-11-06). 여기서는 목록만 먼저 읽고,
// 파일 diff 는 펼칠 때 하나씩, 크기 한도 안에서 읽는다.
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { constants } from "node:fs";
import { access, lstat, stat } from "node:fs/promises";
import { delimiter, isAbsolute, normalize, relative, resolve, sep } from "node:path";

import type { GitActionResult, GitChangedFile, GitFileAction, GitStatusResult } from "../shared/bridge";
import { isConflictStatus, stageState } from "../shared/gitChange";
import { t } from "../shared/i18n";
import { readUntrackedFile } from "./gitFileContent";
export { readGitFileDiff } from "./gitFileDiff";

const GIT_TIMEOUT_MS = 15_000;
/** 목록 출력의 한도이다. 이보다 크면 잘린 목록을 보여 준다. */
const STATUS_OUTPUT_LIMIT = 4 << 20;

export interface GitOutput {
  stdout: string;
  code: number | null;
  truncated: boolean;
  timedOut: boolean;
  stderr: string;
}

export const NOT_A_REPOSITORY = t("main.notRepository");
/**
 * 위 폴더까지 찾아도 저장소가 없다는 글이다. 가리키는 곳을 잃은 `.git` 파일은 괄호 없이 말하므로 맞지 않는다.
 * git 은 사용자의 언어로 말한다. 영어와 한국어가 아니면 git 의 글이 그대로 보인다.
 */
// 번역 안 함: git 이 출력한 글을 읽는다
const OUTSIDE_REPOSITORY = /not a git repository \(or any|\) 깃 저장소가 아닙니다/;

export function failureMessage(output: GitOutput, fallback: string): string {
  if (output.timedOut) {
    return t("main.gitTimeout");
  }
  if (OUTSIDE_REPOSITORY.test(output.stderr)) return NOT_A_REPOSITORY;
  return output.stderr.trim() || fallback;
}

/**
 * git 이 다른 프로그램을 띄우지 않게 하는 설정이다. Windows 에서 콘솔 없이 실행한 git 이 `git-lfs` 같은 콘솔
 * 프로그램을 띄우면 그 프로그램마다 터미널 창이 새로 뜬다 (2026-11-06, 전역 `filter.lfs.process` 가 있는 PC).
 * shortcut: LFS 필터를 끄므로, 내용은 같고 시각만 바뀐 LFS 파일이 "수정" 으로 보일 수 있다.
 */
export const NO_HELPER_PROGRAMS = [
  "-c", "filter.lfs.process=",
  "-c", "filter.lfs.clean=",
  "-c", "filter.lfs.smudge=",
  "-c", "filter.lfs.required=false",
  "-c", "core.fsmonitor=false",
];

/** 실패한 까닭으로 남기는 글자 수이다. hook 의 기록은 시험 하나의 실패까지 담는다. */
const ERROR_CHARS = 2000, HOOK_LOG_CHARS = 8000;

export interface GitReadOptions {
  env: Record<string, string>;
  configuration?: string[];
}

export const LOCAL_GIT_READ: GitReadOptions = {
  env: { GIT_OPTIONAL_LOCKS: "0", GIT_NO_LAZY_FETCH: "1", GIT_ALLOW_PROTOCOL: "" },
};

/**
 * Resolve Git from the app's explicitly configured absolute PATH entries, never the requested
 * worktree. On Windows, spawning a bare executable name also searches the child's cwd.
 * Relative and empty PATH entries are deliberately ignored on every platform.
 */
async function resolveGitExecutable(): Promise<string> {
  const executable = process.platform === "win32" ? "git.exe" : "git";
  const pathValue = process.env.PATH ?? (process.platform === "win32" ? "" : "/usr/bin:/bin");
  for (const entry of pathValue.split(delimiter)) {
    const directory = process.platform === "win32" && entry.startsWith('"') && entry.endsWith('"')
      ? entry.slice(1, -1) : entry;
    if (!isAbsolute(directory)) continue;
    const candidate = resolve(directory, executable);
    try {
      if (!(await stat(candidate)).isFile()) continue;
      await access(candidate, constants.X_OK);
      return candidate;
    } catch {
      // Try the next configured directory.
    }
  }
  throw new Error(t("main.gitMissing"));
}

/**
 * git 을 셸 없이 실행하고 출력은 한도까지만 모은다. Windows 에서 콘솔 창을 띄우지 않는다. `userSettings` 이면 사용자의 git
 * 설정을 그대로 쓴다. `-c` 설정은 hook 안의 git 도 물려받아서, 필터를 끄면 hook 이 LFS 파일의 원본을 스테이지한다.
 */
export async function runGit(cwd: string, args: string[], limit: number, options: Partial<GitReadOptions> & { timeoutMs?: number; stdin?: string; userSettings?: boolean; encoding?: "latin1"; /** 표준 출력은 hook 이 쓴 기록이다. `stderr` 에 온 차례대로 합치고, 길어도 git 을 끝내지 않는다. */ hookLog?: boolean } = {}): Promise<GitOutput> {
  const executable = await resolveGitExecutable();
  return new Promise((resolvePromise, reject) => {
    const child = spawn(executable, [...(options.userSettings ? [] : ["-c", "core.quotePath=false", ...NO_HELPER_PROGRAMS]), ...(options.configuration ?? []), ...args], {
      cwd,
      windowsHide: true,
      ...(options.env ? { env: { ...process.env, ...options.env } } : {}),
    });
    const chunks: Buffer[] = [];
    let size = 0;
    let truncated = false;
    let stderr = "";
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      child.kill();
    }, options.timeoutMs ?? GIT_TIMEOUT_MS);
    /** 글자가 조각 사이에서 나뉘어도 깨지지 않게 흐름마다 따로 읽는다. */
    const record = () => {
      const decoder = new TextDecoder();
      return (chunk: Buffer) => { stderr = (stderr + decoder.decode(chunk, { stream: true })).slice(options.hookLog ? -HOOK_LOG_CHARS : -ERROR_CHARS); };
    };
    child.stderr.on("data", record());
    if (options.hookLog) child.stdout.on("data", record());
    else child.stdout.on("data", (chunk: Buffer) => {
      if (truncated) return;
      chunks.push(chunk);
      size += chunk.length;
      if (size > limit) {
        truncated = true;
        child.kill();
      }
    });
    child.on("error", (error) => {
      clearTimeout(timer);
      reject(error);
    });
    child.on("close", (code) => {
      clearTimeout(timer);
      const stdout = Buffer.concat(chunks).subarray(0, limit).toString(options.encoding ?? "utf8");
      resolvePromise({ stdout, code: truncated ? 0 : code, truncated, timedOut, stderr });
    });
    // Git can close its input early when a patch is rejected. Its exit status reports the failure.
    child.stdin.on("error", (error: NodeJS.ErrnoException) => {
      if (error.code !== "EPIPE") reject(error);
    });
    child.stdin.end(options.stdin);
  });
}

/** `## ` 줄의 브랜치 이름이다. upstream 과 앞뒤 커밋 수는 뺀다. 첫 커밋 전에도 이름이 있고, 분리된 HEAD 는 이름이 없다. */
function statusBranch(header: string): string | null {
  return header === "HEAD (no branch)" ? null : header.replace(/^No commits yet on /, "").split("...")[0]!;
}

/** `git status --porcelain=v1 -z --branch` 출력을 읽는다. 이름 바꾸기는 새 경로와 이전 경로가 함께 온다. */
export function parsePorcelainStatus(output: string): { branch: string | null; files: GitChangedFile[] } {
  const entries = output.split("\0");
  let branch: string | null = null;
  const files: GitChangedFile[] = [];
  for (let index = 0; index < entries.length; index += 1) {
    const entry = entries[index]!;
    if (entry.startsWith("## ")) {
      branch = statusBranch(entry.slice(3));
      continue;
    }
    if (entry.length < 4) continue;
    const status = entry.slice(0, 2);
    const path = entry.slice(3);
    const renamed = status.includes("R") || status.includes("C");
    const originalPath = renamed ? (entries[index + 1] ?? null) : null;
    if (renamed) index += 1;
    files.push({
      path,
      originalPath,
      status,
      untracked: status === "??",
      directory: path.endsWith("/"),
      added: null,
      removed: null,
    });
  }
  return { branch, files };
}

/** `git diff HEAD --numstat -z` 출력을 경로별 줄 수로 바꾼다. 바이너리 파일은 "-" 이므로 null 이다. */
export function parseNumstat(output: string): Map<string, { added: number | null; removed: number | null }> {
  const counts = new Map<string, { added: number | null; removed: number | null }>();
  const entries = output.split("\0");
  for (let index = 0; index < entries.length; index += 1) {
    const match = /^(-|\d+)\t(-|\d+)\t(.*)$/s.exec(entries[index]!);
    if (!match) continue;
    const value = {
      added: match[1] === "-" ? null : Number(match[1]),
      removed: match[2] === "-" ? null : Number(match[2]),
    };
    if (match[3] === "") {
      // 이름 바꾸기: 다음 두 항목이 이전 경로와 새 경로이다.
      counts.set(entries[index + 2] ?? "", value);
      index += 2;
    } else {
      counts.set(match[3]!, value);
    }
  }
  return counts;
}

export async function requireDirectory(cwd: unknown): Promise<string> {
  if (typeof cwd !== "string" || !isAbsolute(cwd)) {
    throw new Error(t("main.folderAbsolute"));
  }
  const info = await stat(cwd).catch(() => null);
  if (!info?.isDirectory()) {
    throw new Error(t("main.folderMissing"));
  }
  return cwd;
}

/** 이 저장소의 작업 트리 가운데 `branch` 를 꺼내 둔 폴더이다. git 은 한 브랜치를 한 곳에만 꺼낸다. 없거나 지운 폴더이면 null 이다. */
export async function branchFolder(cwd: string, branch: string): Promise<string | null> {
  const output = await runGit(cwd, ["worktree", "list", "--porcelain"], 1 << 20);
  const entry = output.stdout.split(/\r?\n\r?\n/).map((block) => block.split(/\r?\n/)).find((lines) => lines.includes(`branch refs/heads/${branch}`));
  const path = entry?.[0]?.startsWith("worktree ") ? resolve(entry[0].slice("worktree ".length)) : null;
  return path && requireDirectory(path).catch(() => null);
}

/** A parent segment is dangerous; an ordinary filename such as ..notes is not. */
export function isOutsideRoot(pathFromRoot: string): boolean {
  return pathFromRoot === ".." || pathFromRoot.startsWith(`..${sep}`) || isAbsolute(pathFromRoot);
}

/** 작업 폴더 안의 상대 경로만 받는다. renderer 가 보낸 경로로 폴더 밖 파일을 읽지 않게 한다. */
export function resolveInside(root: string, path: unknown): string {
  if (typeof path !== "string" || path.length === 0 || isAbsolute(path)) {
    throw new Error(t("main.filePathInvalid"));
  }
  const target = resolve(root, normalize(path));
  const fromRoot = relative(root, target);
  if (fromRoot === "" || isOutsideRoot(fromRoot)) {
    throw new Error(t("main.outsideFolder"));
  }
  return target;
}

export async function localWorktreeRead(cwd: string): Promise<GitReadOptions> {
  const configuration = ["-c", "diff.autoRefreshIndex=false"];
  // Git can invoke repository-configured clean and process filters while comparing the worktree.
  const filters = await runGit(cwd, ["config", "--null", "--name-only", "--get-regexp", "^filter\\..+\\.(clean|process|smudge|required)$"], 64 * 1024, LOCAL_GIT_READ);
  const names = new Set(filters.stdout.split("\0").filter(Boolean));
  if (filters.truncated || filters.timedOut || (filters.code !== 0 && filters.code !== 1) ||
    [...names].some((name) => !/^filter\.[^=\r\n]+\.(clean|process|smudge|required)$/.test(name))) {
    throw new Error(t("main.filterUnreadable"));
  }
  for (const name of names) configuration.push("-c", name + "=" + (name.endsWith(".required") ? "false" : ""));
  return { ...LOCAL_GIT_READ, configuration };
}

/** git 은 새 폴더를 한 줄로 알린다. 안의 파일도 하나씩 검토하도록 파일로 나눈다. 파일이 아주 많은 폴더는 한 줄로 둔다. */
async function expandNewFolders(root: string, files: GitChangedFile[], options?: GitReadOptions): Promise<GitChangedFile[]> {
  if (!files.some((file) => file.directory)) return files;
  const output = await runGit(root, ["ls-files", "-o", "--exclude-standard", "-z"], STATUS_OUTPUT_LIMIT, options);
  if (output.code !== 0 || output.truncated) return files;
  const paths = output.stdout.split("\0").filter(Boolean);
  return files.flatMap((file) => {
    const inside = file.directory ? paths.filter((path) => path.startsWith(file.path)) : [];
    if (inside.length === 0 || inside.length > FOLDER_FILE_LIMIT) return [file];
    // 다른 git 저장소는 그 안에서도 `/` 로 끝나는 한 줄이다.
    return inside.map((path) => ({ ...file, path, directory: path.endsWith("/"), newFolder: file.path }));
  });
}

/**
 * git diff 는 추적하지 않는 파일을 세지 않는다. 그 줄 수를 파일에서 센다.
 * shortcut: 새 파일이 한도보다 많으면 세지 않는다. 필요하면 화면에 보이는 파일만 센다.
 */
async function countNewFiles(root: string, files: GitChangedFile[]): Promise<GitChangedFile[]> {
  const added = new Map<GitChangedFile, number>();
  const fresh = files.filter((file) => file.untracked && !file.directory);
  if (fresh.length > FOLDER_FILE_LIMIT) return files;
  for (let start = 0; start < fresh.length; start += NEW_FILE_BATCH) {
    await Promise.all(fresh.slice(start, start + NEW_FILE_BATCH).map(async (file) => {
      const content = await readUntrackedFile(root, resolve(root, file.path)).catch(() => null);
      if (content?.kind !== "content" || content.truncated) return;
      const lines = content.text.split("\n");
      added.set(file, lines.at(-1) === "" ? lines.length - 1 : lines.length);
    }));
  }
  return files.map((file) => (added.has(file) ? { ...file, added: added.get(file)!, removed: 0 } : file));
}

/** 무엇을 커밋하는지의 지문이다. 같은 경로에 다른 내용을 스테이지해도, 브랜치나 HEAD 가 바뀌어도 달라진다. */
async function readStagedId(cwd: string, options?: GitReadOptions): Promise<{ stagedId?: string; headOid?: string }> {
  const parts = await Promise.all([
    runGit(cwd, ["symbolic-ref", "-q", "HEAD"], 4096, options),
    runGit(cwd, ["rev-parse", "--verify", "-q", "HEAD"], 256, options),
    runGit(cwd, ["diff", "--cached", "--raw", "-z", "--no-abbrev", "--no-renames", "--no-relative", "--ignore-submodules=none", "--no-ext-diff"], STATUS_OUTPUT_LIMIT, options),
  ]);
  const staged = parts[2], headOid = parts[1].stdout.trim();
  return {
    ...(staged.code === 0 && !staged.truncated ? { stagedId: createHash("sha256").update(JSON.stringify(parts.map((part) => part.stdout))).digest("hex") } : {}),
    ...(headOid ? { headOid } : {}),
  };
}

export async function readGitStatus(cwdInput: unknown, localOnly = false): Promise<GitStatusResult> {
  const cwd = await requireDirectory(cwdInput);
  const options = localOnly ? await localWorktreeRead(cwd) : undefined;
  // 목록보다 먼저 읽는다. 그 사이에 스테이지가 바뀌면 목록에 없는 변경을 커밋하지 않고 거절한다.
  const ids = await readStagedId(cwd, options);
  const submodules = localOnly ? ["--ignore-submodules=dirty"] : [];
  const status = await runGit(cwd, ["status", "--porcelain=v1", "-z", "--branch", "--untracked-files=normal", ...submodules], STATUS_OUTPUT_LIMIT, options);
  if (status.code !== 0) {
    // 말없이 끝난 git 은 저장소가 없다는 뜻이 아니다.
    const message = failureMessage(status, t("main.gitCommandFailed", { command: "status" }));
    return { ok: false, message, ...(message === NOT_A_REPOSITORY ? { outsideRepository: true } : {}) };
  }
  const parsed = parsePorcelainStatus(status.stdout);
  // 첫 커밋 전에는 HEAD 가 없어서 실패한다. 그때는 줄 수 없이 목록만 보여 준다.
  const numstat = await runGit(cwd, ["diff", "HEAD", "--numstat", "-z", "--no-relative", "--no-ext-diff", "--no-textconv", ...submodules], STATUS_OUTPUT_LIMIT, options);
  const counts = numstat.code === 0 ? parseNumstat(numstat.stdout) : new Map();
  const files = parsed.files.map((file) => ({ ...file, ...(counts.get(file.path) ?? {}) }));
  const result = { ok: true, branch: parsed.branch, truncated: status.truncated, ...ids } as const;
  if (!files.some((file) => file.untracked)) return { ...result, files };
  const top = await runGit(cwd, ["rev-parse", "--show-toplevel"], 4096, options);
  if (top.code !== 0) return { ...result, files };
  const root = resolve(top.stdout.trim());
  return { ...result, files: await countNewFiles(root, await expandNewFolders(root, files, options)) };
}


export interface RepositoryFile {
  cwd: string;
  /** 저장소 루트의 절대 경로이다. */
  root: string;
  /** 루트 기준의 경로이다 (`/` 구분). */
  relativePath: string;
  /** 파일의 절대 경로이다. */
  target: string;
  /** 저장소 루트 기준의 git 경로 지정이다. */
  pathspec: string;
}

/**
 * renderer 가 보낸 경로를 저장소 안의 파일로 확인한다.
 * status 의 경로는 cwd 가 아니라 저장소 루트 기준이다. cwd 가 하위 폴더여도 루트에서 찾는다.
 */
export async function repositoryFile(cwdInput: unknown, path: unknown): Promise<RepositoryFile> {
  const cwd = await requireDirectory(cwdInput);
  const top = await runGit(cwd, ["rev-parse", "--show-toplevel"], 4096);
  if (top.code !== 0) {
    throw new Error(failureMessage(top, t("main.notGit")));
  }
  const root = resolve(top.stdout.trim());
  const target = resolveInside(root, path);
  const relativePath = relative(root, target).split(sep).join("/");
  // literal: 경로의 `*` 같은 문자를 패턴으로 읽지 않는다.
  return { cwd, root, relativePath, target, pathspec: `:(top,literal)${relativePath}` };
}

/** 편집기로 열 파일의 절대 경로이다. 저장소 밖의 경로는 거절한다. */
export async function resolveGitFile(cwdInput: unknown, path: unknown): Promise<string> {
  return (await repositoryFile(cwdInput, path)).target;
}

const GIT_FILE_ACTIONS: readonly GitFileAction[] = ["stage", "unstage", "discard"];
export const FILTER_MESSAGE = t("main.filterFile");
/** 새 폴더를 파일로 나누거나 한 번에 스테이지하는 파일 수의 한도이다. */
const FOLDER_FILE_LIMIT = 200;
/** 한 번에 읽는 새 파일의 수이다. 파일 하나에 메모리를 1 MB 까지 쓴다. */
const NEW_FILE_BATCH = 16;
const ATTRIBUTE_BATCH = 50;

/** 확인을 마친 git 동작이다. `planGitFileAction` 만 만든다. */
interface GitFilePlanGuard {
  headOid: string | null;
  indexEntries: string;
  targetState: string | null;
  originalState: string | null;
}

export interface GitFilePlan {
  cwd: string;
  root: string;
  action: GitFileAction;
  status: string;
  commands: string[][];
  path: string;
  originalPath: string | null;
  guard: GitFilePlanGuard;
}

export type GitFilePlanResult = { ok: true; plan: GitFilePlan } | { ok: false; message: string };

function refuse(message: string): GitFilePlanResult {
  return { ok: false, message };
}

/** `discard` 가 실행할 git 명령이다. 상태(porcelain 두 글자)에 따라 다르다. 충돌 상태와 폴더는 받지 않는다. */
export function discardCommands(status: string, pathspec: string, originalPathspec: string | null): string[][] {
  const restore = (spec: string) => ["restore", "--staged", "--worktree", "--source=HEAD", "--", spec];
  if (status === "??") return [["clean", "-f", "--", pathspec]];
  // 새로 더한 파일과 복사한 파일은 HEAD 에 없다. 지우면 된다.
  if (status.startsWith("A") || status.startsWith("C")) return [["rm", "-f", "-q", "--", pathspec]];
  // 이름을 바꾼 파일은 새 경로를 지우고 이전 경로를 되살린다.
  if (status.startsWith("R") && originalPathspec) return [["rm", "-f", "-q", "--", pathspec], restore(originalPathspec)];
  // 스테이지하지 않은 이름 바꾸기이다. 이전 경로는 index 에 남아 있다. HEAD 로 되살리면 스테이지한 변경을 잃는다.
  if (status.endsWith("R") && originalPathspec) return [["rm", "-f", "-q", "--", pathspec], ["restore", "--worktree", "--", originalPathspec]];
  return [restore(pathspec)];
}

/**
 * 이 파일의 지금 상태를 git 에서 읽는다. renderer 가 보낸 상태는 쓰지 않는다. 오래된 목록이나 꾸민 값으로 다른
 * 명령을 고르지 못하게 한다. 이름 바꾸기는 경로를 좁혀 읽으면 보이지 않으므로 전체 목록에서 찾는다.
 */
export async function currentChange(file: RepositoryFile, options?: GitReadOptions): Promise<GitChangedFile | null> {
  const submodules = options ? ["--ignore-submodules=dirty"] : [];
  const status = await runGit(file.root, ["status", "--porcelain=v1", "-z", "--untracked-files=normal", ...submodules], STATUS_OUTPUT_LIMIT, options);
  if (status.code !== 0 || status.truncated || status.timedOut) {
    throw new Error(failureMessage(status, t("main.gitStatusFailed")));
  }
  const { files } = parsePorcelainStatus(status.stdout);
  // 폴더의 경로는 `/` 로 끝난다.
  const isThis = (path: string) => path.replace(/\/$/, "") === file.relativePath;
  const change = files.find((entry) => isThis(entry.path));
  if (change) return change;
  // 새 폴더 안의 파일은 목록에 폴더로만 있다.
  const folder = files.find((entry) => entry.directory && file.relativePath.startsWith(entry.path));
  const inside = folder && (await untrackedFilesIn(file, options))?.find(isThis);
  return inside ? { ...folder, path: inside, directory: inside.endsWith("/") } : null;
}

/**
 * 경로 중 하나라도 `filter` 속성(LFS 등)이 있는지 본다. 이 모듈은 git 이 필터 프로그램을 띄우지 않게 한다
 * (`NO_HELPER_PROGRAMS`). 그 상태로 스테이지하면 포인터가 아니라 원본이 들어가고, 되돌리면 포인터 파일이 작업 폴더에 써진다.
 */
export async function anyContentFilter(root: string, relativePaths: readonly string[]): Promise<boolean> {
  for (let start = 0; start < relativePaths.length; start += ATTRIBUTE_BATCH) {
    // check-attr 는 경로 지정이 아니라 경로를 받는다. 그래서 루트에서 루트 기준 경로로 묻는다. 출력은 `경로 NUL 속성 NUL 값 NUL` 이다.
    const output = await runGit(root, ["check-attr", "-z", "filter", "--", ...relativePaths.slice(start, start + ATTRIBUTE_BATCH)], STATUS_OUTPUT_LIMIT);
    if (output.code !== 0 || output.truncated) {
      throw new Error(failureMessage(output, t("main.gitCheckAttrFailed")));
    }
    const fields = output.stdout.split("\0");
    for (let index = 2; index < fields.length; index += 3) {
      if (fields[index] !== "unspecified" && fields[index] !== "unset") return true;
    }
  }
  return false;
}

/** 새 폴더 안의 추적하지 않는 파일이다. 한도보다 많으면 null 이다. */
async function untrackedFilesIn(file: RepositoryFile, options?: GitReadOptions): Promise<string[] | null> {
  const output = await runGit(file.root, ["ls-files", "-o", "--exclude-standard", "-z", "--", file.pathspec], STATUS_OUTPUT_LIMIT, options);
  if (output.code !== 0) {
    throw new Error(failureMessage(output, t("main.gitLsFilesFailed")));
  }
  const paths = output.stdout.split("\0").filter((path) => path.length > 0);
  return output.truncated || paths.length > FOLDER_FILE_LIMIT ? null : paths;
}

/**
 * 파일 하나의 스테이지, 스테이지 취소, 변경 버리기를 확인하고 실행할 명령을 정한다. 아무것도 바꾸지 않는다.
 * shortcut: `filter` 속성이 있는 파일(LFS), 충돌 상태의 파일, 폴더 버리기는 거절한다. 필요하면 필터를 켠 git 실행과
 * 충돌 해결 화면을 따로 만든다.
 */
export async function planGitFileAction(cwdInput: unknown, action: unknown, path: unknown): Promise<GitFilePlanResult> {
  if (!GIT_FILE_ACTIONS.includes(action as GitFileAction)) {
    throw new Error(t("main.gitRequestInvalid"));
  }
  const file = await repositoryFile(cwdInput, path);
  const change = await currentChange(file);
  if (!change) return refuse(t("main.notInChanges"));
  if (isConflictStatus(change.status)) return refuse(t("main.fileConflict"));
  const original = change.originalPath ? await repositoryFile(file.root, change.originalPath) : null;
  const plan = async (commands: string[][]): Promise<GitFilePlanResult> => ({
    ok: true,
    plan: {
      cwd: file.cwd,
      root: file.root,
      action: action as GitFileAction,
      status: change.status,
      commands,
      path: change.path,
      originalPath: change.originalPath,
      guard: await snapshotGitFilePlan(file, original),
    },
  });

  if (action === "unstage") {
    if (!stageState(change).staged) return refuse(t("main.nothingStaged"));
    const specs = [...(original ? [original.pathspec] : []), file.pathspec];
    // 첫 커밋 전에는 HEAD 가 없어서 `restore --staged` 가 실패한다.
    const head = await runGit(file.root, ["rev-parse", "--verify", "-q", "HEAD"], 4096);
    return plan([head.code === 0 ? ["restore", "--staged", "--", ...specs] : ["rm", "--cached", "-f", "-q", "--", ...specs]]);
  }
  if (change.directory) {
    if (action === "discard") return refuse(t("main.discardFolder"));
    const inside = await untrackedFilesIn(file);
    if (!inside) return refuse(t("main.folderTooLarge", { limit: FOLDER_FILE_LIMIT }));
    if (await anyContentFilter(file.root, inside)) return refuse(FILTER_MESSAGE);
    return plan([["add", "-A", "--", file.pathspec]]);
  }
  if (await anyContentFilter(file.root, [file.relativePath, ...(original ? [original.relativePath] : [])])) return refuse(FILTER_MESSAGE);
  // 추적하는 파일을 지우고 같은 이름의 폴더를 만들었으면 `-A` 는 그 폴더의 파일까지 올린다.
  if (action === "stage") return plan([["add", change.untracked ? "-A" : "-u", "--", file.pathspec]]);
  // 이전 경로에 새 파일이 생겼으면 되살릴 때 그 파일을 덮어쓴다.
  if (change.status.includes("R") && original && (await pathFingerprint(original.target))) {
    return refuse(t("main.originalPathTaken", { path: change.originalPath! }));
  }
  return plan(discardCommands(change.status, file.pathspec, original?.pathspec ?? null));
}

/** 확인을 마친 동작을 실행한다. `discard` 는 되돌릴 수 없다. 부르는 쪽이 사용자에게 먼저 확인한다. */
export const CHANGED_SINCE_CONFIRMATION = t("main.changedInConfirm");

async function pathFingerprint(path: string): Promise<string | null> {
  // lstat detects a symlink placed at a missing old name without following it.
  const info = await lstat(path).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT" || error.code === "ENOTDIR") return null;
    throw error;
  });
  if (!info) return null;
  return [info.dev, info.ino, info.mode, info.size, info.mtimeMs, info.ctimeMs].join(":");
}

export async function snapshotGitFilePlan(file: RepositoryFile, original: RepositoryFile | null): Promise<GitFilePlanGuard> {
  const [head, indexEntries, targetState, originalState] = await Promise.all([
    runGit(file.root, ["rev-parse", "--verify", "-q", "HEAD"], 256),
    runGit(file.root, ["ls-files", "--stage", "-z", "--", file.pathspec, ...(original ? [original.pathspec] : [])], STATUS_OUTPUT_LIMIT),
    pathFingerprint(file.target),
    original ? pathFingerprint(original.target) : Promise.resolve(null),
  ]);
  if (head.timedOut || indexEntries.code !== 0 || indexEntries.truncated || indexEntries.timedOut) {
    throw new Error(t("main.gitStateUnknown"));
  }
  return {
    headOid: head.code === 0 ? head.stdout.trim() : null,
    indexEntries: indexEntries.stdout,
    targetState,
    originalState,
  };
}

async function gitFilePlanIsCurrent(plan: GitFilePlan): Promise<boolean> {
  const file = await repositoryFile(plan.cwd, plan.path);
  if (file.root !== plan.root) return false;
  const current = await currentChange(file);
  if (!current || current.status !== plan.status || current.originalPath !== plan.originalPath) return false;
  const original = plan.originalPath ? await repositoryFile(file.root, plan.originalPath) : null;
  const actual = await snapshotGitFilePlan(file, original);
  return actual.headOid === plan.guard.headOid &&
    actual.indexEntries === plan.guard.indexEntries &&
    actual.targetState === plan.guard.targetState &&
    actual.originalState === plan.guard.originalState;
}

export async function executeGitFilePlan(plan: GitFilePlan): Promise<GitActionResult> {
  // The confirmation dialog may have been open while Git and the paths changed.
  // Reject a stale plan before even the first destructive command executes.
  if (!(await gitFilePlanIsCurrent(plan))) return { ok: false, message: CHANGED_SINCE_CONFIRMATION };
  for (const args of plan.commands) {
    if (plan.action === "discard" && plan.status.includes("R") && plan.originalPath) {
      const original = await repositoryFile(plan.cwd, plan.originalPath);
      // A new file at the former name must not be clobbered by rename restore.
      if (await pathFingerprint(original.target)) return { ok: false, message: CHANGED_SINCE_CONFIRMATION };
    }
    const output = await runGit(plan.cwd, args, 4096);
    if (output.code !== 0) {
      return { ok: false, message: failureMessage(output, t("main.gitCommandFailed", { command: args[0]! })) };
    }
  }
  return { ok: true };
}

/** 파일을 VS Code 나 그 파생(`editor`)으로 여는 주소이다. 드라이브 문자(`C:`)는 그대로 두고 나머지 구간만 인코딩한다. */
export function editorUrl(target: string, line?: number, editor = "vscode"): string {
  const parts = target.split(/[\\/]/);
  return `${editor}://file/${parts.map((part, index) => (index === 0 && /^[A-Za-z]:$/.test(part) ? part : encodeURIComponent(part))).join("/")}${line ? `:${line}` : ""}`;
}
