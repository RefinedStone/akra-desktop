// 답의 링크로 연 파일과 답의 그림이다. 주소는 모델이 적은 것이므로 아무것도 실행하지 않는다: 글은 편집기에서, HTML 은
// 브라우저에서 열고, 폴더와 나머지는 파일 관리자에서 보이기만 한다 (macOS 의 앱은 폴더이다).
import { readFile, readlink, realpath, stat } from "node:fs/promises";
import { dirname, isAbsolute, join, parse, posix, relative, resolve, sep } from "node:path";

import { isMedia } from "../shared/answerMedia";
import { t } from "../shared/i18n";
import { readGitHubRepository } from "./gitBranch";
import { LOCAL_GIT_READ, requireDirectory, runGit } from "./gitStatus";

const IMAGE_NAME = /\.(png|jpe?g|gif|webp)$/i;
const NOT_FOR_EDITOR = /\.(pdf|docx?|xlsx?|pptx?|zip|7z|rar|gz|tar|iso|exe|msi|msix|appx|dll|lnk|dmg|pkg|jar|scpt)$/i;
const PAGE_NAME = /\.html?$/i;
/** 사람이 눌러 실행하라고 준 파일이다. 줄을 가리키면 고칠 글이다. */
const SCRIPT_NAME = /\.(cmd|bat|command)$/i;
export const IMAGE_LIMIT_BYTES = 20_000_000;
const DOCUMENT_NAME = /\.(md|markdown)$/i;
const DOCUMENT_LIMIT_BYTES = 2_000_000;
const NETWORK_PATH = /^[\\/]{2}(?!\?[\\/][A-Za-z]:)/;
const LINK_LIMIT = 20;
const NAME_LIMIT = 200;
/** 답이 적은 커밋이다. 확장자가 없어서 파일의 이름이 아니다. */
const COMMIT_ID = /^[0-9a-f]{7,40}$/;
const ISSUE_NUMBER = /^#[1-9]\d{0,8}$/;
const SAME_NAME_LIMIT = 20;
const FILE_LIST_LIMIT_BYTES = 32 << 20;

export interface AnswerFileTarget {
  target: string;
  /** 보통 파일의 크기이다. 폴더와 장치는 null 이다. */
  size: number | null;
  opens: "editor" | "browser" | "file-manager";
  line: number | undefined;
}

/**
 * `from` 아래의 심볼릭 링크가 네트워크 경로를 가리키는지 본다. 저장소에 든 링크일 수 있다. 링크를 따라가면 이미 접속한 뒤이므로
 * 한 칸씩 링크의 글만 읽는다.
 */
export async function leadsToNetwork(from: string, target: string, read: (path: string) => Promise<string> = readlink, links = 0): Promise<boolean> {
  const parts = relative(from, target).split(sep).filter(Boolean);
  let current = from;
  for (const [index, part] of parts.entries()) {
    current = join(current, part);
    const link = await read(current).catch(() => null);
    if (link === null) continue;
    if (NETWORK_PATH.test(link) || links >= LINK_LIMIT) return true;
    const next = resolve(dirname(current), link, ...parts.slice(index + 1));
    return leadsToNetwork(parse(next).root, next, read, links + 1);
  }
  return false;
}

export async function resolveAnswerFile(folder: unknown, path: unknown, line: unknown): Promise<AnswerFileTarget> {
  if (typeof path !== "string" || path === "" || path.includes("\0")) throw new Error(t("main.notFilePath"));
  // 네트워크 경로는 있는지 묻기만 해도 그 서버에 이 PC 의 로그인 정보가 간다.
  const refused = new Error(t("main.networkFile"));
  if (/^[\\/]{2}/.test(path)) throw refused;
  // 작업 폴더는 사용자가 연 곳이라 네트워크(WSL 등)여도 된다. 상대 경로는 그 서버를 벗어나지 못한다.
  const target = isAbsolute(path) ? resolve(path) : resolve(await requireDirectory(folder), path);
  const work = typeof folder === "string" && isAbsolute(folder) ? resolve(folder) : null;
  if (await leadsToNetwork(work && target.startsWith(work + sep) ? work : parse(target).root, target)) throw refused;
  const info = await stat(target).catch(() => null);
  if (!info) throw new Error(t("main.fileNotHere"));
  const at = typeof line === "number" && Number.isSafeInteger(line) && line > 0 ? line : undefined;
  const text = info.isFile() && !IMAGE_NAME.test(target) && !isMedia(target) && !NOT_FOR_EDITOR.test(target);
  // macOS 는 링크가 가리키는 파일의 앱으로 연다. `a.html` 이 스크립트의 링크이면 터미널이 그것을 실행한다.
  const page = !at && PAGE_NAME.test(target) && PAGE_NAME.test(await realpath(target));
  const opens = !text || (!at && SCRIPT_NAME.test(target)) ? "file-manager" : page ? "browser" : "editor";
  return { target, size: info.isFile() ? info.size : null, opens, line: at };
}

/** 여는 쪽은 네트워크의 절대 경로를 거절한다. 작업 폴더가 네트워크(WSL 등)에 있으면 그 폴더에서 시작하는 경로를 준다. */
export const openablePath = (folder: string, target: string): string => NETWORK_PATH.test(target) ? relative(folder, target) : target;

/** 저장소에 있는 커밋의 전체 ID 이다. 없거나 둘 이상이면 null 이다. 원격에 묻지 않는다. */
async function findCommits(folder: unknown, ids: string[]): Promise<(string | null)[]> {
  const read = await runGit(await requireDirectory(folder), ["cat-file", "--batch-check"], 1 << 16, { ...LOCAL_GIT_READ, stdin: ids.map((id) => `${id}^{commit}\n`).join("") });
  const lines = read.code === 0 ? read.stdout.split("\n") : [];
  return ids.map((_, index) => /^([0-9a-f]{40,64}) commit /.exec(lines[index] ?? "")?.[1] ?? null);
}

/** `#123` 의 GitHub 주소이다. PR 의 번호이면 GitHub 가 PR 로 옮겨 준다. 그 번호가 있는지는 묻지 않는다. */
async function findIssues(folder: unknown, numbers: string[]): Promise<(string | null)[]> {
  const repository = await readGitHubRepository(folder);
  return numbers.map((number) => repository && `https://github.com/${repository}/issues/${number.slice(1)}`);
}

/** 답이 적은 이름마다 파일의 경로, 커밋의 전체 ID, 또는 `#123` 의 주소이다. 받은 차례대로 주고, 없는 이름은 null 이다. */
export async function findAnswerFiles(folder: unknown, names: unknown): Promise<(string | null)[]> {
  if (!Array.isArray(names) || names.length > NAME_LIMIT || !names.every((name) => typeof name === "string")) throw new Error(t("main.notFileNames"));
  const finderOf = (name: string) => COMMIT_ID.test(name) ? findCommits : ISSUE_NUMBER.test(name) ? findIssues : findFiles;
  const found = new Map<string, string | null>();
  await Promise.all([findCommits, findIssues, findFiles].map(async (find) => {
    const own = (names as string[]).filter((name) => finderOf(name) === find);
    // Git 이 없어도 다른 종류의 이름은 찾는다.
    if (own.length > 0) (await find(folder, own).catch(() => [])).forEach((each, index) => found.set(own[index]!, each));
  }));
  return (names as string[]).map((name) => found.get(name) ?? null);
}

/**
 * 답이 코드로 적은 이름의 파일이다 (`App.tsx`, `src/app.ts`). 작업 폴더에서 찾고, 없으면 저장소에서 그렇게 끝나는 파일이
 * 하나뿐일 때 그 파일이다. 둘 이상이면 고르지 않는다. 받은 차례대로 주고, 파일이 아닌 이름은 null 이다. 폴더는 절대 경로일 때만 주고,
 * 끝에 구분자를 붙인다: 화면은 확장자로 문서와 그림을 고르는데, 폴더의 이름도 `notes.md` 일 수 있다.
 */
async function findFiles(folder: unknown, names: string[]): Promise<(string | null)[]> {
  const file = (from: unknown, path: string) => resolveAnswerFile(from, path, null).then(({ target, size }) => size !== null ? openablePath(String(folder), target) : isAbsolute(path) ? join(target, sep) : null, () => null);
  const found = await Promise.all(names.map((name) => file(folder, name)));
  if (found.every((path, index) => path || isAbsolute(names[index]!))) return found;
  const top = await requireDirectory(folder).then((cwd) => runGit(cwd, ["rev-parse", "--show-toplevel"], 4096), () => null);
  if (top?.code !== 0) return found;
  const root = resolve(top.stdout.trim());
  const list = await runGit(root, ["ls-files", "-co", "--exclude-standard", "-z"], FILE_LIST_LIMIT_BYTES);
  if (list.code !== 0 || list.truncated) return found;
  const written = names.map((name) => name.replaceAll("\\", "/").replace(/^\.\//, ""));
  const sameName = new Map(written.map((name) => [posix.basename(name), new Set<string>()]));
  for (const path of list.stdout.split("\0")) sameName.get(path.slice(path.lastIndexOf("/") + 1))?.add(path);
  return Promise.all(found.map(async (known, index) => {
    const name = written[index]!;
    if (known || name === "" || isAbsolute(name)) return known;
    const listed = [...sameName.get(posix.basename(name))!].filter((path) => path === name || path.endsWith(`/${name}`));
    if (listed.length > SAME_NAME_LIMIT) return null;
    // 옮기거나 지운 파일은 스테이지할 때까지 목록에 남는다.
    const [only, other] = (await Promise.all(listed.map((path) => file(root, path)))).filter((path) => path !== null);
    return only && !other ? only : null;
  }));
}

/** 그림의 형식이다. 이름이 아니라 첫 바이트를 본다. */
function imageType(bytes: Buffer): string | null {
  if (bytes.subarray(0, 4).toString("latin1") === "\x89PNG") return "image/png";
  if (bytes.subarray(0, 3).toString("hex") === "ffd8ff") return "image/jpeg";
  if (bytes.subarray(0, 4).toString("latin1") === "GIF8") return "image/gif";
  return bytes.subarray(0, 4).toString("latin1") === "RIFF" && bytes.subarray(8, 12).toString("latin1") === "WEBP" ? "image/webp" : null;
}

/** 그림의 `data:` 주소이다. 그림이 아니면 null 이다. */
export function imageUrl(bytes: Buffer): string | null {
  const type = imageType(bytes);
  return type && `data:${type};base64,${bytes.toString("base64")}`;
}

/** 답이 가리키는 마크다운 문서의 글이다. */
export async function readAnswerDocument(folder: unknown, path: unknown): Promise<string> {
  if (typeof path !== "string" || !DOCUMENT_NAME.test(path)) throw new Error(t("main.notMarkdown"));
  const { target, size } = await resolveAnswerFile(folder, path, null);
  if (size === null || size > DOCUMENT_LIMIT_BYTES) throw new Error(t("main.documentInvalid"));
  return readFile(target, "utf8");
}

/** 답의 그림을 `data:` 주소로 준다. 화면은 이 PC 의 파일을 직접 읽지 못한다 (CSP). */
export async function readAnswerImage(folder: unknown, path: unknown): Promise<string> {
  if (typeof path !== "string" || !IMAGE_NAME.test(path)) throw new Error(t("main.notImage"));
  const { target, size } = await resolveAnswerFile(folder, path, null);
  if (size === null || size > IMAGE_LIMIT_BYTES) throw new Error(t("main.imageInvalid"));
  const url = imageUrl(await readFile(target));
  if (!url) throw new Error(t("main.notImage"));
  return url;
}
