// 스킬 파일 묶음과 매니페스트 해시이다 (#2383). 설치 폴더와 내려받은 묶음에 같은 규칙을 쓴다.
//
// 매니페스트 해시 규칙 v1:
// - 대상은 스킬 폴더 아래의 모든 일반 파일이다 (`SKILL.md` 만이 아니다). `.DS_Store` 는 뺀다.
// - 경로는 스킬 폴더 기준이고 `/` 로 나눈다. 코드 단위 순서로 정렬한다.
// - 파일마다 `<경로>\0<내용의 sha256 hex>\n` 을 이어 붙여 sha256 을 구한다. 결과는 `v1:<hex>` 이다.
// - 내용은 바이트 그대로이다. 줄바꿈을 바꾸지 않는다: CRLF 로 바뀐 복사본은 다른 묶음이다.
// - 실행 권한은 넣지 않는다. Windows 에서 읽을 수 없다.
import { createHash } from "node:crypto";
import { lstatSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { t } from "../shared/i18n";

const MANIFEST_VERSION = 1;

/** shortcut: 고정 한도이다. 스킬은 작은 글 묶음이다. 더 큰 스킬이 나오면 설정으로 옮긴다. */
export const SKILL_LIMITS = { files: 500, fileBytes: 2 * 1024 * 1024, totalBytes: 16 * 1024 * 1024 };

const IGNORED_NAMES = new Set([".DS_Store"]);

export interface SkillFile {
  /** 스킬 폴더 기준 경로이다 (`/` 구분). */
  path: string;
  bytes: Buffer;
  executable: boolean;
}

/** 스킬 묶음으로 받을 수 없는 내용이다 (링크, 비정상 파일, 루트 밖 경로, 한도 초과). */
export class SkillBundleError extends Error {}

function sha256(data: string | Buffer): string {
  return createHash("sha256").update(data).digest("hex");
}

export function manifestHash(files: readonly Pick<SkillFile, "path" | "bytes">[]): string {
  const lines = files
    .map((file) => `${file.path}\0${sha256(file.bytes)}\n`)
    .sort((left, right) => (left < right ? -1 : left > right ? 1 : 0));
  return `v${MANIFEST_VERSION}:${sha256(lines.join(""))}`;
}

// Windows 가 파일 이름에 받지 않는 글자와 예약 이름이다. macOS 에서 받은 묶음도 Windows 에 쓸 수 있어야 한다.
const FORBIDDEN_CHARACTERS = /[\0-\x1f<>:"|?*\\]/;
const RESERVED_NAMES = /^(con|prn|aux|nul|com[1-9]|lpt[1-9])(\..*)?$/i;

/** 스킬 폴더 기준 경로를 검사한다. 받을 수 없으면 이유를 돌려준다. */
export function relativePathProblem(path: string): string | null {
  if (path.length === 0) return t("main.pathEmpty");
  if (path.startsWith("/")) return t("main.pathAbsolute");
  for (const segment of path.split("/")) {
    if (segment === "" || segment === "." || segment === "..") return t("main.pathEscapes");
    if (FORBIDDEN_CHARACTERS.test(segment)) return t("main.pathCharacter");
    if (RESERVED_NAMES.test(segment) || /[. ]$/.test(segment)) return t("main.pathWindows");
    if (segment.toLowerCase() === ".git") return t("main.pathGit");
  }
  return null;
}

/** 묶음 전체를 검사한다: 경로, 대소문자만 다른 중복, 파일 수와 크기 한도. */
export function assertBundle(files: readonly SkillFile[]): void {
  if (files.length > SKILL_LIMITS.files) throw new SkillBundleError(t("main.bundleFiles", { number: files.length, limit: SKILL_LIMITS.files }));
  const seen = new Set<string>();
  let total = 0;
  for (const file of files) {
    const problem = relativePathProblem(file.path);
    if (problem) throw new SkillBundleError(t("main.bundlePath", { problem, path: JSON.stringify(file.path) }));
    // 대소문자를 구분하지 않는 파일시스템에서는 두 파일이 하나를 덮어쓴다.
    const folded = file.path.toLowerCase();
    if (seen.has(folded)) throw new SkillBundleError(t("main.bundleCase", { path: file.path }));
    seen.add(folded);
    if (file.bytes.length > SKILL_LIMITS.fileBytes) throw new SkillBundleError(t("main.bundleFileSize", { path: file.path }));
    total += file.bytes.length;
  }
  if (total > SKILL_LIMITS.totalBytes) throw new SkillBundleError(t("main.bundleSize"));
  if (!files.some((file) => file.path === "SKILL.md")) throw new SkillBundleError(t("main.bundleNoSkill"));
}

/**
 * 폴더의 파일 묶음을 읽는다. 링크를 따라가지 않는다: 심볼릭 링크나 일반 파일이 아닌 것(소켓, 장치)이 있으면
 * 묶음 전체를 거절한다.
 */
export function readSkillFiles(directory: string): SkillFile[] {
  const files: SkillFile[] = [];
  const walk = (absolute: string, relative: string): void => {
    for (const name of readdirSync(absolute).sort()) {
      if (IGNORED_NAMES.has(name)) continue;
      const path = relative ? `${relative}/${name}` : name;
      const target = join(absolute, name);
      const stat = lstatSync(target);
      if (stat.isSymbolicLink()) throw new SkillBundleError(t("main.bundleLink", { path }));
      if (stat.isDirectory()) {
        walk(target, path);
      } else if (stat.isFile()) {
        if (stat.size > SKILL_LIMITS.fileBytes) throw new SkillBundleError(t("main.bundleFileSize", { path }));
        if (files.length >= SKILL_LIMITS.files) throw new SkillBundleError(t("main.bundleFilesLimit", { limit: SKILL_LIMITS.files }));
        files.push({ path, bytes: readFileSync(target), executable: (stat.mode & 0o111) !== 0 });
      } else {
        throw new SkillBundleError(t("main.bundleNotFile", { path }));
      }
    }
  };
  const root = lstatSync(directory);
  if (root.isSymbolicLink() || !root.isDirectory()) throw new SkillBundleError(t("main.skillFolderInvalid"));
  walk(directory, "");
  assertBundle(files);
  return files;
}
