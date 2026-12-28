// `npm run dev` 전에(predev) 개발 실행에 필요한 두 가지를 준비한다.
// 1. Electron 바이너리: 저장소 검사(check_node_surfaces.sh)는 `ELECTRON_SKIP_BINARY_DOWNLOAD=1 npm ci` 로
//    node_modules 를 다시 설치하므로, 검사 뒤에는 바이너리가 없어 `Electron uninstall` 오류가 난다.
// 2. akra-gateway: 앱은 ../target 의 빌드를 띄운다. cargo 로 빌드해서 Rust 변경이 바로 반영되게 한다. 옆의 `akra` CLI 도
//    빌드한다: Gateway 가 띄우는 Codex 턴이 kernel skill 로 이 CLI 를 부른다 (plan 45 §5.7).
import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { isMain } from "../../scripts/is-main.mjs";

/** electron 패키지의 install.js 가 바이너리를 내려받아 path.txt 를 남겼는지 본다. */
export function electronBinaryReady(electronRoot, exists = existsSync, readText = readUtf8) {
  const pathFile = join(electronRoot, "path.txt");
  if (!exists(pathFile)) {
    return false;
  }
  return exists(join(electronRoot, "dist", readText(pathFile).trim()));
}

/** Gateway 를 빌드하지 않아도 되는 이유를 돌려준다. 빌드해야 하면 null 이다. */
export function gatewayBuildSkipReason(env) {
  if (env.AKRA_DESKTOP_BLUEPRINT === "1") {
    return "AKRA_DESKTOP_BLUEPRINT is set; the blueprint screen uses no gateway";
  }
  if (env.AKRA_GATEWAY_ENDPOINT) {
    return "AKRA_GATEWAY_ENDPOINT is set; the app uses that gateway";
  }
  if (env.AKRA_GATEWAY_BIN) {
    return "AKRA_GATEWAY_BIN is set; the app starts that executable";
  }
  return null;
}

const EXE = process.platform === "win32" ? ".exe" : "";

/** cargo 를 실행할 환경이다. PATH 에 없으면 rustup 이 설치한 폴더에서 찾아 PATH 앞에 넣는다. 어디에도 없으면 null 이다. */
export function cargoEnvironment(env, channel, home = homedir(), exists = existsSync, list = readNames) {
  const key = Object.keys(env).find((name) => name.toUpperCase() === "PATH") ?? "PATH";
  const folders = (env[key] ?? "").split(delimiter).filter(Boolean);
  const hasCargo = (folder) => exists(join(folder, `cargo${EXE}`));
  if (folders.some(hasCargo)) {
    return env;
  }
  const toolchains = join(env.RUSTUP_HOME || join(home, ".rustup"), "toolchains");
  const installed = list(toolchains).filter((name) => name.startsWith(`${channel}-`)).map((name) => join(toolchains, name, "bin"));
  const found = [join(env.CARGO_HOME || join(home, ".cargo"), "bin"), ...installed].find(hasCargo);
  return found ? { ...env, [key]: [found, ...folders].join(delimiter) } : null;
}

function readNames(folder) {
  return existsSync(folder) ? readdirSync(folder) : [];
}

/** 앱이 켤 Gateway 이다: release 와 debug 중 새것이다 (`src/main/gatewayEndpoint.ts` 와 같다). 빌드한 것이 없으면 null 이다. */
function builtGateway(repositoryRoot) {
  const built = ["release", "debug"].map((profile) => join(repositoryRoot, "target", profile, `akra-gateway${EXE}`)).filter((path) => existsSync(path));
  return built.map((path) => ({ path, at: statSync(path).mtime })).sort((left, right) => right.at - left.at)[0] ?? null;
}

/** 앱이 켤 Gateway 가 Rust 소스보다 오래되었으면 그 Gateway 이다. cargo 도 파일의 때로 다시 빌드할지 정한다. */
export function outdatedGateway(repositoryRoot) {
  const gateway = builtGateway(repositoryRoot);
  if (!gateway) {
    return null;
  }
  const sources = ["crates", "src"].flatMap((folder) => readdirSync(join(repositoryRoot, folder), { recursive: true }).map((name) => join(folder, name)));
  const files = ["Cargo.toml", "Cargo.lock", ...sources].map((name) => statSync(join(repositoryRoot, name)));
  return files.some((file) => file.isFile() && file.mtime > gateway.at) ? gateway : null;
}

/**
 * 앞서 켠 Gateway 가 쉬고 있으면 멈춘다. 앱을 닫아도 10분 동안 남는다. 그대로 두면 새 앱이 옛 Gateway 에 연결하고, Windows 에서는
 * 실행 중인 파일을 바꾸지 못해 빌드가 실패한다. 일하고 있거나 다른 창이 쓰면 Gateway 가 거절한다.
 */
function stopIdleGateway(repositoryRoot) {
  const gateway = builtGateway(repositoryRoot);
  const akra = gateway && join(dirname(gateway.path), `akra${EXE}`);
  if (!akra || !existsSync(akra)) {
    return;
  }
  const stopped = spawnSync(akra, ["gateway", "stop", "--json"], { encoding: "utf8", timeout: 30_000, windowsHide: true });
  if (stopped.status !== 0) {
    console.warn("prepare-dev: a running akra-gateway is busy or did not answer; the app may connect to that older build");
    console.warn(`prepare-dev: ${(stopped.stdout || stopped.stderr || stopped.error?.message || "").trim()}`);
  }
}

function readUtf8(path) {
  return readFileSync(path, "utf8");
}

function ensureElectronBinary(desktopRoot) {
  const electronRoot = join(desktopRoot, "node_modules", "electron");
  if (electronBinaryReady(electronRoot)) {
    return;
  }
  console.log("prepare-dev: Electron binary is missing; downloading it");
  const env = { ...process.env };
  delete env.ELECTRON_SKIP_BINARY_DOWNLOAD;
  const result = spawnSync(process.execPath, [join(electronRoot, "install.js")], { stdio: "inherit", env });
  if (result.status !== 0 || !electronBinaryReady(electronRoot)) {
    console.error("prepare-dev: Electron download failed; run `npm ci` in desktop/ and try again");
    process.exit(1);
  }
}

function buildGateway(repositoryRoot) {
  const skipReason = gatewayBuildSkipReason(process.env);
  if (skipReason) {
    console.log(`prepare-dev: skip akra-gateway build (${skipReason})`);
    return;
  }
  const channel = /^channel\s*=\s*"(.+)"/m.exec(readUtf8(join(repositoryRoot, "rust-toolchain.toml")))?.[1];
  const env = cargoEnvironment(process.env, channel);
  if (!env) {
    const outdated = outdatedGateway(repositoryRoot);
    if (outdated) {
      // 새 화면이 옛 Gateway 와 돌면 새 기능이 조용히 없다.
      console.error(`prepare-dev: cargo is not installed and ${outdated.path} (${outdated.at.toISOString()}) is older than its sources`);
      console.error(`prepare-dev: install Rust ${channel}, or set AKRA_GATEWAY_BIN to use that older build`);
      process.exit(1);
    }
    // cargo 가 없어도 이미 빌드된 Gateway 나 PATH 의 Gateway 로 앱을 열 수 있다.
    console.warn("prepare-dev: cargo is not installed; using an existing akra-gateway");
    return;
  }
  stopIdleGateway(repositoryRoot);
  console.log("prepare-dev: cargo build --bin akra-gateway --bin akra");
  const result = spawnSync("cargo", ["build", "--bin", "akra-gateway", "--bin", "akra"], {
    cwd: repositoryRoot,
    stdio: "inherit",
    // 이 Gateway 는 사람이 온종일 쓴다. 최적화하지 않으면 수백 MB 의 Claude 기록을 여는 데 네 배쯤 걸린다. 고친 뒤의 빌드는 같은
    // 시간이 걸린다. Cargo.toml 에 두지 않는다: 시험과 CI 의 빌드까지 느려진다.
    env: { CARGO_PROFILE_DEV_OPT_LEVEL: "1", ...env },
  });
  if (result.status !== 0) {
    console.error(`prepare-dev: akra-gateway build failed${result.error ? ` (${result.error.message})` : ""}`);
    process.exit(result.status ?? 1);
  }
}

if (isMain(import.meta.url)) {
  const desktopRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
  ensureElectronBinary(desktopRoot);
  buildGateway(resolve(desktopRoot, ".."));
}
