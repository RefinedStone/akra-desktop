import { accessSync, constants, statSync } from "node:fs";
import { posix, win32 } from "node:path";

/** Finder starts an app with the system folders only. Homebrew installs `gh` in these two. */
const HOMEBREW_DIRECTORIES = ["/usr/local/bin", "/opt/homebrew/bin"];

/** Appended, so the user's own order still wins. Children, such as the Gateway, inherit it. */
export function addHomebrewPath(env: NodeJS.ProcessEnv, platform: NodeJS.Platform = process.platform): void {
  if (platform !== "darwin" || !env.PATH) return;
  const entries = env.PATH.split(":");
  env.PATH = [...entries, ...HOMEBREW_DIRECTORIES.filter(directory => !entries.includes(directory))].join(":");
}

/** Resolve in Desktop main before a helper switches cwd to a renderer-selected workspace. */
export function resolveGatewayExecutablePath(
  command: string,
  platform: NodeJS.Platform = process.platform,
  env: NodeJS.ProcessEnv = process.env,
  cwd: string = process.cwd(),
  executable: (path: string) => boolean = isExecutable,
): string | null {
  if (!command || command.includes("\0")) return null;
  const paths = platform === "win32" ? win32 : posix;
  const names = platform === "win32" && !paths.extname(command) ? [command + ".exe", command] : [command];
  const locate = (directory: string) => names.map(name => paths.resolve(directory, name)).find(executable) ?? null;
  if (paths.isAbsolute(command) || command.includes("/") || (platform === "win32" && command.includes("\\"))) {
    return locate(cwd);
  }
  if (platform === "win32" && command.includes(":")) return null;
  const searchPath = platform === "win32"
    ? Object.entries(env).find(([key]) => key.toLowerCase() === "path")?.[1]
    : env.PATH;
  if (searchPath === undefined) return null;
  for (const entry of searchPath.split(platform === "win32" ? ";" : ":")) {
    const directory = platform === "win32" ? entry.replace(/^"(.*)"$/, "$1") : entry;
    const found = locate(paths.resolve(cwd, directory));
    if (found) return found;
  }
  return null;
}

function isExecutable(path: string): boolean {
  try {
    accessSync(path, constants.X_OK);
    return statSync(path).isFile();
  } catch {
    return false;
  }
}
