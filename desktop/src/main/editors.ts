// 파일을 여는 편집기이다 (plan 26 D3). VS Code 와 그 파생은 등록한 주소로, JetBrains 제품은 실행 파일로 연다. 파일은 실행하지 않는다.
import { spawn } from "node:child_process";
import { once } from "node:events";
import { readdir, stat } from "node:fs/promises";
import { delimiter, dirname, isAbsolute, join } from "node:path";

import type { Editor } from "../shared/settings";
import { editorUrl } from "./gitStatus";

/** 이름이 곧 주소의 앞이다: `cursor://file/…`. 앞의 것을 먼저 고른다. */
const BY_ADDRESS = { vscode: "VS Code", "vscode-insiders": "VS Code Insiders", vscodium: "VSCodium", cursor: "Cursor", windsurf: "Windsurf", antigravity: "Antigravity", kiro: "Kiro", trae: "Trae", zed: "Zed" };
/** 이름이 곧 실행 파일이다: `idea64.exe`, `idea`. */
const JETBRAINS = { idea: "IntelliJ IDEA", webstorm: "WebStorm", pycharm: "PyCharm", rider: "Rider", rustrover: "RustRover", clion: "CLion", goland: "GoLand", phpstorm: "PhpStorm", rubymine: "RubyMine", studio: "Android Studio" };

export interface FoundEditor extends Editor {
  /** 없으면 주소로 연다. */
  executable?: string;
}

/** 실행 파일이 있을 만한 폴더이다. 앞의 것이 이긴다: 사용자가 정한 `PATH` 의 순서, 그다음 설치 폴더의 새 버전. */
export async function programFolders(platform: NodeJS.Platform, env: NodeJS.ProcessEnv): Promise<string[]> {
  const inside = async (folder: string | undefined, child: string) =>
    folder ? (await readdir(folder).catch(() => [])).sort((a, b) => b.localeCompare(a, "en", { numeric: true })).map((name) => join(folder, name, child)) : [];
  const onPath = (env.PATH ?? "").split(delimiter).filter((folder) => isAbsolute(folder));
  if (platform === "darwin") return [...onPath, ...await inside(env.HOME && join(env.HOME, "Applications"), "Contents/MacOS"), ...await inside("/Applications", "Contents/MacOS")];
  if (platform !== "win32") return onPath;
  const programs = env.ProgramFiles, own = env.LOCALAPPDATA;
  return [...onPath, ...await inside(programs && join(programs, "JetBrains"), "bin"), ...await inside(own && join(own, "Programs"), "bin"), ...await inside(programs && join(programs, "Android"), "bin")];
}

export async function findJetBrains(folders: readonly string[], platform: NodeJS.Platform): Promise<FoundEditor[]> {
  const suffix = platform === "win32" ? "64.exe" : "";
  const found = await Promise.all(Object.entries(JETBRAINS).map(async ([id, name]) => {
    const files = await Promise.all(folders.map((folder) => join(folder, id + suffix)).map((file) => stat(file).then((info) => info.isFile() ? file : null, () => null)));
    const executable = files.find((file) => file !== null);
    return executable ? { id, name, executable } : null;
  }));
  return found.filter((editor) => editor !== null);
}

export function findByAddress(registered: (address: string) => boolean): FoundEditor[] {
  return Object.entries(BY_ADDRESS).filter(([id]) => registered(`${id}://`)).map(([id, name]) => ({ id, name }));
}

/** 고른 편집기이다. 고르지 않았거나 지운 편집기이면 처음 찾은 것이다. 없거나 파일 관리자를 골랐으면 null 이다. */
export function chosenEditor(found: readonly FoundEditor[], choice: string): FoundEditor | null {
  return choice === "folder" ? null : found.find(({ id }) => id === choice) ?? found[0] ?? null;
}

/** 편집기를 시작하지 못하면 거절한다. */
export async function openWith({ id, executable }: FoundEditor, target: string, line: number | undefined, openAddress: (url: string) => Promise<void>): Promise<void> {
  if (!executable) return openAddress(editorUrl(target, line, id));
  // 앱의 폴더에서 시작하면 편집기가 켜져 있는 동안 앱을 갱신하지 못한다.
  const child = spawn(executable, [...(line ? ["--line", String(line)] : []), target], { cwd: dirname(executable), detached: true, stdio: "ignore" });
  await once(child, "spawn");
  child.unref();
}
