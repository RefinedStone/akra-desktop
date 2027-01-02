// 버리는 홈에서 실제 Gateway, 실제 장부, 실제 Codex 의 기록 읽기를 띄운다. 대화는 모두 지어낸 것이고 봇은 가짜이다 (contextCodex.cjs).
// 사용자의 `$AKRA_HOME`, `$CODEX_HOME`, `~/.claude` 를 읽지 않는다. 로컬 확장의 장부도 열지 않는다 (`REAL_FOLDER`).
import assert from "node:assert/strict";
import { execFile, execFileSync, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { existsSync, chmodSync, copyFileSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, renameSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { connect } from "node:net";
import { homedir, userInfo } from "node:os";
import { basename, delimiter, dirname, isAbsolute, join, relative, sep } from "node:path";

import WebSocket, { WebSocketServer } from "ws";

const DAY = 86_400_000;
const WINDOWS = process.platform === "win32";
/** Gateway 가 환경 변수를 보지 않고 운영체제가 아는 홈의 폴더를 여는 요청이다. 앱은 붙을 때마다 부르므로 Gateway 에 보내지 않는다 (#4629). */
const REAL_FOLDER = "akra/kernel/extensions/attach";
const wait = (ms) => new Promise((done) => setTimeout(done, ms));

const inside = (folder, path) => {
  const way = relative(folder, path);
  return way !== ".." && !way.startsWith(`..${sep}`) && !isAbsolute(way);
};
/** 사용자의 홈과 그 아래를 여는 것을 막는다. `folder` 는 버리는 `root` 의 아래에 있어야 한다. 링크와 짧은 이름을 풀고 견준다. */
export function assertThrowaway(name, folder, root) {
  const real = realpathSync.native(folder), base = realpathSync.native(root);
  // `HOME` 을 바꾼 셸에서도 진짜 홈을 막는다. 대소문자만 다른 것도 같은 홈으로 본다.
  const mine = [homedir(), userInfo().homedir].some((home) => inside(realpathSync.native(home).toLowerCase(), real.toLowerCase()));
  assert.ok(real !== base && inside(base, real) && !mine, `${name} must be a throwaway folder`);
}

/** npm 이 Windows 에 만드는 `codex.cmd` 이다. Gateway 는 이 모양만 읽는다. */
const SHIM = ["@ECHO off", "GOTO start", ":find_dp0", "SET dp0=%~dp0", "EXIT /b", ":start", "SETLOCAL", "CALL :find_dp0", "",
  'IF EXIST "%dp0%\\node.exe" (', '  SET "_prog=%dp0%\\node.exe"', ") ELSE (", '  SET "_prog=node"', "  SET PATHEXT=%PATHEXT:;.JS;=;%", ")", "",
  'endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & "%_prog%"  "%dp0%\\node_modules\\@openai\\codex\\bin\\codex.js" %*', ""].join("\r\n");

/** `folder` 는 링크를 푼 경로이다. Gateway 처럼 root 와 나만 쓸 수 있는 조상만 믿는다. `/tmp` 처럼 누구나 쓰는 폴더의 아래에서는 가짜 `gh` 가 거절된다. */
export function assertPrivate(folder) {
  for (let at = folder, below; at !== below; below = at, at = dirname(at)) {
    const { mode, uid } = statSync(at);
    assert.ok((uid === 0 || uid === process.getuid()) && (mode & 0o022) === 0, `${folder}: others can write to ${at}, so the Gateway trusts no program below it`);
  }
}

/** 소켓의 경로는 100자를 넘을 수 없으므로 짧은 폴더이다. Windows 의 임시 폴더는 사용자의 홈 안이므로 `ProgramData` 를 쓴다. */
export function privateBase(env = process.env) {
  if (WINDOWS) return env.ProgramData;
  // macOS 에는 `XDG_RUNTIME_DIR` 가 없다. 운영체제가 사용자마다 0700 으로 만든 폴더를 묻는다.
  const folder = process.platform === "darwin" ? execFileSync("/usr/bin/getconf", ["DARWIN_USER_TEMP_DIR"], { encoding: "utf8" }).trim() : env.XDG_RUNTIME_DIR;
  assert.ok(folder, "Set XDG_RUNTIME_DIR to a short folder that only you can write, such as /run/user/<uid>.");
  const real = realpathSync.native(folder);
  assertPrivate(real);
  return real;
}
export const throwawayRoot = (base = privateBase()) => realpathSync.native(mkdtempSync(join(base, "akc.")));

/** 앱과 Gateway 사이의 연결이다. 시험이 이것만 끊을 수 있다. `REAL_FOLDER` 는 여기서 거절하고 넘기지 않는다. */
export function relay(endpoint, socket, inspect) {
  const links = new Set(), accept = new WebSocketServer({ noServer: true, perMessageDeflate: false });
  let withheld = 0;
  const server = createServer().on("upgrade", (request, link, head) => {
    links.add(link);
    // Gateway 가 없으면 앱도 붙지 못한다: 앱의 연결은 Gateway 에 닿은 뒤에 연다.
    const upstream = new WebSocket(`ws://localhost${request.url}`, { createConnection: () => connect(socket), perMessageDeflate: false });
    link.on("error", () => link.destroy()).on("close", () => { links.delete(link); upstream.terminate(); });
    upstream.on("error", () => link.destroy()).on("close", () => link.destroy());
    upstream.once("open", () => accept.handleUpgrade(request, link, head, (app) => {
      // 결과를 만들지 않는다. 실제 전송이나 응답을 보류해 두 창의 경합과 응답 유실을 만든다.
      const forward = (from, to, data, binary) => {
        const send = () => to.send(data, { binary });
        if (!inspect?.(from, JSON.parse(data), send, link)) send();
      };
      upstream.on("message", (data, binary) => forward("gateway", app, data, binary));
      app.on("error", () => link.destroy()).on("message", (data, binary) => {
        const { id, method } = JSON.parse(data);
        if (method !== REAL_FOLDER) return forward("app", upstream, data, binary);
        withheld += 1;
        app.send(JSON.stringify({ jsonrpc: "2.0", id, error: { code: -32601, message: "not in this test" } }));
      });
    }));
  }).listen(endpoint);
  const disconnect = () => { for (const link of links) link.destroy(); };
  return {
    withheld: () => withheld,
    disconnect,
    close() {
      server.close();
      // 창이 연결을 열다 닫히면 아직 upgrade되지 않은 파이프는 links에 없다.
      server.closeAllConnections();
      disconnect();
    },
  };
}

export function createWorld({ gateway, codex, workGateway, inspect }) {
  assert.ok(gateway && existsSync(gateway), "Set AKRA_GATEWAY_BIN to a built akra-gateway.");
  assert.ok(codex && existsSync(codex), "Set AKRA_CODEX_ENTRY to the Codex CLI entry script.");
  const git = WINDOWS ? process.env.PATH.split(delimiter).map((folder) => join(folder, "git.exe")).find((file) => existsSync(file)) : "/usr/bin/git";
  assert.ok(git, "git.exe must be on PATH.");
  if (workGateway) assert.ok(isAbsolute(workGateway) && existsSync(workGateway), "Missing Gateway test executable");
  const root = throwawayRoot();
  const at = (...names) => join(root, ...names);
  for (const name of ["akra", "codex", "home", "claude", "bin", "bot", "work", "tmp"]) mkdirSync(at(name), { mode: 0o700 });
  if (workGateway) {
    mkdirSync(at("effects"), { mode: 0o700 });
    writeFileSync(at("effects", "fixture"), "akra-many-projects-v1");
  }
  copyFileSync(join(import.meta.dirname, "contextCodex.cjs"), at("bin", "codex"));
  chmodSync(at("bin", "codex"), 0o755);
  if (WINDOWS) {
    const launcher = at("bin", "node_modules", "@openai", "codex", "bin");
    mkdirSync(launcher, { recursive: true });
    writeFileSync(join(launcher, "codex.js"), 'require("../../../../codex");\n');
    writeFileSync(at("bin", "codex.cmd"), SHIM);
  }
  writeFileSync(at("bin", "real-codex"), realpathSync(codex));
  // 가짜 `gh` 이다. Gateway 는 진짜 실행 파일만 믿으므로 Node 를 그 이름으로 둔다. `gh api …` 는 홈의 `api` 를 돌리고, 다른 명령은 실패한다.
  // Homebrew Node는 실행 파일 옆 libnode를 읽으므로 macOS에서는 원위치에서 실행한다.
  if (process.platform === "darwin") symlinkSync(process.execPath, at("bin", "gh"));
  else copyFileSync(process.execPath, at("bin", WINDOWS ? "gh.exe" : "gh"));
  const repositories = {};
  writeFileSync(at("home", "api"), `const { readFileSync, appendFileSync } = require("node:fs");
const [, name] = /^repos\\/(sample\\/[a-z]+)$/.exec(process.argv[4]);
const known = JSON.parse(readFileSync("repositories.json"));
if (Object.keys(known).length && !Object.hasOwn(known, name)) throw new Error("unknown repository");
const result = known[name] ?? { node_id: "R_fixture", full_name: name, default_branch: "main" };
appendFileSync("lookups.jsonl", JSON.stringify({ args: process.argv.slice(2), result }) + "\\n");
process.stdout.write(JSON.stringify(result));\n`);
  writeFileSync(at("home", "repositories.json"), "{}");
  // 진짜 Codex 는 기록만 읽는다. 로그인이 없고, 부르려고 해도 닿는 곳이 없다.
  writeFileSync(at("codex", "config.toml"), 'chatgpt_base_url = "http://127.0.0.1:9/"\nopenai_base_url = "http://127.0.0.1:9/v1"\ncheck_for_update_on_startup = false\n[analytics]\nenabled = false\n');
  // 이 셸의 값을 물려주지 않는다: 열쇠와 다른 홈이 함께 간다.
  const { SystemRoot, ComSpec } = process.env;
  const homes = {
    HOME: at("home"), AKRA_HOME: at("akra"), CODEX_HOME: at("codex"), CLAUDE_CONFIG_DIR: at("claude"),
    ...(WINDOWS ? { USERPROFILE: at("home"), APPDATA: at("home", "roaming"), LOCALAPPDATA: at("home", "local"), TEMP: at("tmp"), TMP: at("tmp") } : { TMPDIR: at("tmp") }),
  };
  const env = {
    ...homes, LANG: "en_US.UTF-8",
    PATH: [at("bin"), dirname(process.execPath), ...(WINDOWS ? [dirname(git), join(SystemRoot, "System32")] : ["/usr/bin", "/bin"])].join(delimiter),
    ...(WINDOWS && { SystemRoot, ComSpec, PATHEXT: ".COM;.EXE;.BAT;.CMD" }),
    // Akra 와의 대화는 이것이 켜졌을 때만 있다. 로그인이 없으므로 dot 에는 닿지 않는다.
    AKRA_DOTS_CLOUD: "1",
    // 지어낸 원격의 이름이 진짜 GitHub 에 닿지 않는다.
    HTTPS_PROXY: "http://127.0.0.1:9",
  };
  for (const [name, folder] of Object.entries(homes)) {
    mkdirSync(folder, { recursive: true });
    assertThrowaway(name, folder, root);
  }
  const run = (program, args, cwd = root) => execFileSync(program, args, { cwd, env, encoding: "utf8", windowsHide: true, stdio: ["ignore", "pipe", "pipe"] });

  let child, log = "";
  // Windows 의 이름은 사용자와 `AKRA_HOME` 에서 나온다. 만드는 법은 Gateway 만 안다.
  const socket = WINDOWS ? run(gateway, ["--print-endpoint"]).trim() : at("akra", "run", "gateway.sock");
  const endpoint = WINDOWS ? `\\\\.\\pipe\\${basename(root)}` : at("app.sock");
  const app = relay(endpoint, socket, inspect);

  const world = {
    root, env, at, endpoint, log: () => log, withheld: app.withheld,
    /** 사람과 AI 가 번갈아 한 말이다. 턴의 이름은 `turn-<순서>` 이고, 파일은 옛 모양으로 쓴 뒤 `migrate` 가 지금 모양으로 바꾼다. */
    talk(folder, texts, daysAgo) {
      const id = randomUUID(), timestamp = new Date(Date.now() - daysAgo * DAY).toISOString();
      const line = (type, payload) => JSON.stringify({ timestamp, type, payload });
      const lines = [line("session_meta", { id, session_id: id, timestamp, cwd: folder, originator: "codex", cli_version: "0.172.0", source: "cli", model_provider: "openai" })];
      for (let index = 0; index < texts.length; index += 2) {
        const [asked, answered] = [texts[index], texts[index + 1]], turn = `turn-${index / 2}`;
        lines.push(
          line("event_msg", { type: "task_started", turn_id: turn, model_context_window: null }),
          line("response_item", { type: "message", role: "user", content: [{ type: "input_text", text: asked }] }),
          line("event_msg", { type: "user_message", message: asked, images: [], local_images: [] }),
          line("response_item", { type: "message", role: "assistant", content: [{ type: "output_text", text: answered }] }),
          line("event_msg", { type: "agent_message", message: answered, phase: "final_answer" }),
          line("event_msg", { type: "task_complete", turn_id: turn, last_agent_message: answered }));
      }
      const day = timestamp.slice(0, 10), sessions = at("codex", "sessions", ...day.split("-"));
      mkdirSync(sessions, { recursive: true });
      writeFileSync(join(sessions, `rollout-${timestamp.slice(0, 19).replaceAll(":", "-")}-${id}.jsonl`), `${lines.join("\n")}\n`);
      return id;
    },
    /** 저장소 하나이다. `remote` 가 없으면 GitHub 에 묻지 않고, 있으면 가짜 `gh` 가 답한다. */
    repository(name, remote, details) {
      const folder = at("work", name);
      mkdirSync(folder);
      run(git, ["init", "--quiet"], folder);
      if (details) {
        assert.match(remote, /^sample\/[a-z]+$/);
        const { id, branch, code } = details;
        repositories[remote] = { node_id: id, full_name: remote, default_branch: branch };
        writeFileSync(at("home", "repositories.json"), JSON.stringify(repositories));
        run(git, ["symbolic-ref", "HEAD", `refs/heads/${branch}`], folder);
        writeFileSync(join(folder, "index.js"), code);
        run(git, ["add", "index.js"], folder);
      }
      run(git, ["-c", "user.name=fixture", "-c", "user.email=fixture@example.invalid", "commit", "--quiet", "--allow-empty", "-m", "fixture"], folder);
      if (remote) run(git, ["remote", "add", "origin", `https://github.com/${remote}.git`], folder);
      return folder;
    },
    git(folder, ...args) {
      assertThrowaway("repository", folder, at("work"));
      return run(git, ["-c", "user.name=fixture", "-c", "user.email=fixture@example.invalid", ...args], folder).trim();
    },
    migrate() {
      const { outcomes } = JSON.parse(run(process.execPath, [at("bin", "codex"), "migrate-rollouts", "--apply", "--json"]));
      assert.deepEqual([...new Set(outcomes.map((each) => each.status))], ["migrated"]);
      return outcomes.length;
    },
    async start() {
      const args = workGateway ? ["--exact", "--ignored", "composition::akra_work::tests::many_gateway::serve", "--nocapture"] : [];
      child = spawn(workGateway ?? gateway, args, { cwd: root, env, windowsHide: true, stdio: ["ignore", "pipe", "pipe"] });
      const own = child;
      await new Promise((done, fail) => {
        const timer = setTimeout(() => fail(new Error(`the Gateway did not start:\n${log.slice(-2000)}`)), 60_000);
        let started = "";
        const read = (chunk) => { log += chunk; started += chunk; if (/akra-gateway listening on /.test(started)) { clearTimeout(timer); done(); } };
        own.stdout.on("data", read);
        own.stderr.on("data", read);
        own.once("error", fail);
        own.once("exit", (code) => { clearTimeout(timer); fail(new Error(`the Gateway exited with ${code}:\n${log.slice(-2000)}`)); });
      });
      return own.pid;
    },
    async stop(signal = "SIGTERM") {
      const own = child;
      if (!own || own.exitCode !== null || own.signalCode !== null) return;
      const exited = new Promise((done) => own.once("exit", done));
      const force = setTimeout(() => own.kill("SIGKILL"), 10_000);
      // Windows 의 `kill` 은 무엇을 주어도 바로 죽인다. 그래서 끄기를 부탁하고, 안 되면 위의 기한이 끝낸다.
      if (WINDOWS && signal === "SIGTERM") execFile(gateway, ["--stop"], { cwd: root, env, windowsHide: true }, () => {});
      else own.kill(signal);
      await exited;
      clearTimeout(force);
    },
    disconnect: app.disconnect,
    /** 앱과 따로 있는 두 번째 로컬 접속이다. 맥락이 바뀌었다는 알림이 온 때를 `notices` 에 적는다. */
    async second() {
      const socketOf = new WebSocket("ws://localhost/", { createConnection: () => connect(socket), perMessageDeflate: false });
      const waiting = new Map(), notices = [];
      socketOf.on("message", (data) => {
        const { id, method, result, error } = JSON.parse(data);
        if (method === "akra/project/changed") notices.push(performance.now());
        waiting.get(id)?.(error ? new Error(error.message) : null, result);
      });
      await new Promise((done, fail) => { socketOf.once("open", done); socketOf.once("error", fail); });
      const lost = () => { for (const settle of [...waiting.values()]) settle(new Error("the second connection closed")); };
      socketOf.on("error", lost).on("close", lost);
      let last = 0;
      return {
        notices,
        ask: (method, params = {}) => new Promise((done, fail) => {
          const id = last += 1;
          const settle = (error, result) => { clearTimeout(timer); waiting.delete(id); if (error) fail(error); else done(result); };
          const timer = setTimeout(() => settle(new Error(`${method} did not answer`)), 30_000);
          waiting.set(id, settle);
          socketOf.send(JSON.stringify({ jsonrpc: "2.0", id, method, params }), (error) => error && settle(error));
        }),
        close: () => socketOf.close(),
      };
    },
    /** 가짜 봇이 받은 글 가운데 `number` 째이다. 아직 없으면 기다린다. */
    async heard(number) {
      for (let tries = 0; tries < 1_500; tries += 1) {
        if (existsSync(at("bot", `${number}.in.json`))) return JSON.parse(readFileSync(at("bot", `${number}.in.json`), "utf8"));
        await wait(20);
      }
      throw new Error(`the bot was not called ${number} times:\n${log.slice(-3000)}`);
    },
    answer(number, reply) {
      writeFileSync(at("bot", `${number}.part.json`), JSON.stringify(reply));
      renameSync(at("bot", `${number}.part.json`), at("bot", `${number}.out.json`));
    },
    /** 이 글이 맥락의 파일에 있는가. */
    stored: (text) => readdirSync(at("akra", "context")).some((name) => readFileSync(at("akra", "context", name)).includes(text)),
    async close() {
      app.close();
      await world.stop();
      // Windows 는 막 끝난 프로세스가 있던 폴더를 바로 지우지 못한다.
      rmSync(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
    },
  };
  return world;
}
