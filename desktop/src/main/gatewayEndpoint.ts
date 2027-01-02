// Gateway 의 접속 주소와 실행 파일 위치를 정한다 (P-04).
// Windows 프로필 주소는 선택한 native Gateway가 결정한다. Desktop은 profile hash를 만들지 않는다.
import { execFile, spawn } from "node:child_process";
import { statSync } from "node:fs";
import { join, posix, resolve, win32 } from "node:path";

import { t } from "../shared/i18n";
import { resolveGatewayExecutablePath } from "./gatewayExecutablePath";

const ENDPOINT_TIMEOUT_MS = 5_000;
const ENDPOINT_MAX_BYTES = 1_024;
const ENDPOINT_UPDATE_REQUIRED = t("main.endpointUpdate");

export interface GatewayLaunchContext {
  readonly executable: string;
  readonly endpoint: string;
  readonly env: NodeJS.ProcessEnv;
  readonly cwd: string;
}

export interface GatewayLaunchOptions {
  platform?: NodeJS.Platform;
  env?: NodeJS.ProcessEnv;
  cwd?: string;
  signal?: AbortSignal;
  resourcesDir?: string;
}

export function startGatewayDaemon(launch: GatewayLaunchContext, platform: NodeJS.Platform = process.platform): void {
  try {
    const child = spawn(launch.executable, [], {
      // The Windows daemon resolves its own login. No saved credential enters Electron.
      env: platform === "win32" ? { ...launch.env, AKRA_DESKTOP_GATEWAY: "1" } : launch.env,
      cwd: launch.cwd, detached: true, stdio: "ignore", windowsHide: true,
    });
    child.on("error", error => console.error(`akra-gateway could not start: ${error.message}`));
    child.unref();
  } catch (error) {
    console.error(`akra-gateway could not start: ${String(error)}`);
  }
}

/** Capture once: endpoint lookup, daemon and utility processes must use the same profile and binary. */
export async function resolveGatewayLaunchContext(
  repositoryRoot: string,
  options: GatewayLaunchOptions = {},
): Promise<GatewayLaunchContext> {
  const platform = options.platform ?? process.platform;
  const original = options.env ?? process.env;
  // process.env on Windows ignores key case; an ordinary copied object does not.
  const env = Object.freeze(Object.fromEntries(Object.entries(original).map(([key, value]) =>
    [platform === "win32" ? key.toUpperCase() : key, value])));
  const cwd = options.cwd ?? process.cwd();
  const command = resolveGatewayExecutable(repositoryRoot, platform, env, readModifiedAt, options.resourcesDir);
  const selected = resolveGatewayExecutablePath(command, platform, env, cwd);
  if (platform === "win32" && !env.AKRA_GATEWAY_ENDPOINT && !selected) throw endpointFailure();
  const executable = selected ?? command;
  const endpoint = await resolveGatewayEndpoint(platform, env, () => readNativeEndpoint(executable, env, cwd, options.signal));
  return Object.freeze({ executable, endpoint, env, cwd });
}

/** A supervisor forwards both the selected endpoint and binary. A private-looking
 * path alone does not prove it belongs to the active profile. On a mismatch the
 * Web Host can still attach to that target, but must never start a local daemon. */
export async function webHostGatewayOptions(
  launch: GatewayLaunchContext, platform: NodeJS.Platform = process.platform,
): Promise<{ endpoint: string; localControl: true; startDaemon?: () => void }> {
  const attach = { endpoint: launch.endpoint, localControl: true as const };
  if (launch.env.AKRA_WEB_HOST_RUNTIME_OWNER !== "1") return attach;
  const profile = { ...launch.env };
  delete profile.AKRA_GATEWAY_ENDPOINT;
  const env = Object.freeze(profile);
  if (launch.env.AKRA_GATEWAY_ENDPOINT) {
    if (platform === "win32" && !win32.isAbsolute(launch.executable)) return attach;
    try {
      const canonical = await resolveGatewayEndpoint(platform, env,
        () => readNativeEndpoint(launch.executable, env, launch.cwd));
      if (canonical !== launch.endpoint) return attach;
    } catch { return attach; }
  }
  return { ...attach, startDaemon: () => startGatewayDaemon({ ...launch, env }) };
}

export async function resolveGatewayEndpoint(
  platform: NodeJS.Platform = process.platform,
  env: NodeJS.ProcessEnv = process.env,
  readEndpoint: () => Promise<string> = () => Promise.reject(endpointFailure()),
): Promise<string> {
  // 개발과 화면 시험에서 가짜 Gateway 에 붙일 때 쓴다.
  if (env.AKRA_GATEWAY_ENDPOINT && env.AKRA_GATEWAY_ENDPOINT.length > 0) {
    return env.AKRA_GATEWAY_ENDPOINT;
  }
  const akraHome = resolveAkraHome(platform, env);
  if (platform === "win32") {
    try { return parseWindowsGatewayEndpoint(await readEndpoint()); }
    catch { throw endpointFailure(); }
  }
  return join(akraHome, "run", "gateway.sock");
}

/** Accept one native endpoint line, never diagnostics, multiple endpoints or the former SID-only pipe. */
export function parseWindowsGatewayEndpoint(output: string): string {
  const endpoint = output.trim();
  if (!/^\\\\\.\\pipe\\akra-gateway-S-1-\d+(?:-\d+)+-[0-9a-f]{64}$/.test(endpoint)
    || ![endpoint, endpoint + "\n", endpoint + "\r\n"].includes(output)) throw endpointFailure();
  return endpoint;
}

function readNativeEndpoint(
  executable: string, env: NodeJS.ProcessEnv, cwd: string, signal?: AbortSignal,
): Promise<string> {
  return new Promise((accept, reject) => {
    execFile(executable, ["--print-endpoint"], {
      encoding: "utf8", env, cwd, signal, windowsHide: true,
      timeout: ENDPOINT_TIMEOUT_MS, maxBuffer: ENDPOINT_MAX_BYTES,
      // Node terminates only this execFile child on timeout, overflow or cancellation.
      killSignal: "SIGKILL",
    }, (error, stdout) => error ? reject(endpointFailure()) : accept(stdout));
  });
}

function endpointFailure(): Error {
  return new Error(ENDPOINT_UPDATE_REQUIRED);
}

/** Match native configuration and planning: invalid explicit roots never fall back. */
export function resolveAkraHome(platform: NodeJS.Platform, env: NodeJS.ProcessEnv): string {
  const windows = platform === "win32";
  const paths = windows ? win32 : posix;
  const profile = windows ? "USERPROFILE" : "HOME";
  const explicit = env.AKRA_HOME;
  const root = explicit === undefined ? env[profile] : explicit;
  if (!root) throw new Error(explicit === undefined
    ? `AKRA_HOME is unset and ${profile} is unavailable; set an explicit absolute AKRA_HOME`
    : "AKRA_HOME must not be empty; unset it to use the default profile");
  // win32.isAbsolute also accepts a drive-relative root such as backslash-foo.
  const separated = windows ? root.replaceAll(String.fromCharCode(92), "/") : root;
  const fullyQualified = !windows || /^[a-z]:\//i.test(separated) || /^\/\/[^/]+\/[^/]+/.test(separated);
  if (!paths.isAbsolute(root) || !fullyQualified || separated.split("/").includes("..")) {
    throw new Error("AKRA_HOME must be an absolute normalized path");
  }
  return explicit === undefined ? paths.join(root, ".akra") : root;
}

/**
 * 데몬을 시작할 실행 파일이다. 순서: `AKRA_GATEWAY_BIN`, Desktop에 포함된 실행 파일,
 * 저장소에서 더 최근에 빌드한 실행 파일, PATH의 `akra-gateway`.
 */
export function resolveGatewayExecutable(
  repositoryRoot: string,
  platform: NodeJS.Platform = process.platform,
  env: NodeJS.ProcessEnv = process.env,
  modifiedAt: (path: string) => number | null = readModifiedAt,
  resourcesDir?: string,
): string {
  if (env.AKRA_GATEWAY_BIN && env.AKRA_GATEWAY_BIN.length > 0) {
    return env.AKRA_GATEWAY_BIN;
  }
  const fileName = platform === "win32" ? "akra-gateway.exe" : "akra-gateway";
  if (resourcesDir) {
    const bundled = (platform === "win32" ? win32 : posix).join(resourcesDir, "bin", fileName);
    if (modifiedAt(bundled) !== null) return bundled;
  }
  let newest: { path: string; modifiedAt: number } | null = null;
  for (const profile of ["release", "debug"]) {
    const candidate = resolve(repositoryRoot, "target", profile, fileName);
    const time = modifiedAt(candidate);
    if (time !== null && (newest === null || time > newest.modifiedAt)) {
      newest = { path: candidate, modifiedAt: time };
    }
  }
  return newest?.path ?? fileName;
}

function readModifiedAt(path: string): number | null {
  const file = statSync(path, { throwIfNoEntry: false });
  return file?.isFile() ? file.mtimeMs : null;
}
