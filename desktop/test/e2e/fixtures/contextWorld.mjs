// 버리는 홈에서 실제 Gateway, 실제 장부, 실제 Codex 의 기록 읽기를 띄운다. 대화는 모두 지어낸 것이고 봇은 가짜이다 (contextCodex.cjs).
// 사용자의 `$AKRA_HOME`, `$CODEX_HOME`, `~/.claude` 를 읽지 않는다.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { existsSync, chmodSync, copyFileSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { connect, createServer } from "node:net";
import { homedir } from "node:os";
import { delimiter, dirname, join } from "node:path";

import WebSocket from "ws";

const DAY = 86_400_000;
const wait = (ms) => new Promise((done) => setTimeout(done, ms));

/** 소켓의 경로는 100자를 넘을 수 없다. 그래서 `/tmp` 아래의 짧은 폴더이다. */
export function createWorld({ gateway, codex }) {
  assert.ok(gateway && existsSync(gateway), "Set AKRA_GATEWAY_BIN to a built akra-gateway.");
  assert.ok(codex && existsSync(codex), "Set AKRA_CODEX_ENTRY to the Codex CLI entry script.");
  const root = realpathSync(mkdtempSync("/tmp/akc."));
  const at = (...names) => join(root, ...names);
  for (const name of ["akra", "codex", "home", "claude", "bin", "bot", "work", "tmp"]) mkdirSync(at(name), { mode: 0o700 });
  copyFileSync(join(import.meta.dirname, "contextCodex.cjs"), at("bin", "codex"));
  chmodSync(at("bin", "codex"), 0o755);
  writeFileSync(at("bin", "real-codex"), realpathSync(codex));
  // 진짜 Codex 는 기록만 읽는다. 로그인이 없고, 부르려고 해도 닿는 곳이 없다.
  writeFileSync(at("codex", "config.toml"), 'chatgpt_base_url = "http://127.0.0.1:9/"\nopenai_base_url = "http://127.0.0.1:9/v1"\ncheck_for_update_on_startup = false\n[analytics]\nenabled = false\n');
  // 이 셸의 값을 물려주지 않는다: 열쇠와 다른 홈이 함께 간다.
  const env = {
    PATH: [at("bin"), dirname(process.execPath), "/usr/bin", "/bin"].join(delimiter), LANG: "en_US.UTF-8", TMPDIR: at("tmp"),
    HOME: at("home"), AKRA_HOME: at("akra"), CODEX_HOME: at("codex"), CLAUDE_CONFIG_DIR: at("claude"),
    // Akra 와의 대화는 이것이 켜졌을 때만 있다. 로그인이 없으므로 dot 에는 닿지 않는다.
    AKRA_DOTS_CLOUD: "1",
  };
  for (const name of ["AKRA_HOME", "CODEX_HOME", "HOME", "CLAUDE_CONFIG_DIR"]) {
    assert.ok(realpathSync(env[name]).startsWith(`${root}/`) && !realpathSync(env[name]).startsWith(realpathSync(homedir())), `${name} must be a throwaway folder`);
  }
  const run = (program, args, cwd = root) => execFileSync(program, args, { cwd, env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });

  let child, log = "";
  const socket = at("akra", "run", "gateway.sock");
  /** 앱과 Gateway 사이의 연결이다. 시험이 이것만 끊을 수 있다. */
  const links = new Set();
  const proxy = createServer((app) => {
    const upstream = connect(socket);
    links.add(app);
    for (const [from, to] of [[app, upstream], [upstream, app]]) {
      from.pipe(to);
      from.on("error", () => to.destroy());
      from.on("close", () => to.destroy());
    }
    app.on("close", () => links.delete(app));
  }).listen(at("app.sock"));

  const world = {
    root, env, at, endpoint: at("app.sock"), log: () => log,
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
    /** 저장소 하나이다. 원격이 없으므로 GitHub 에 묻지 않는다. */
    repository(name) {
      const folder = at("work", name);
      mkdirSync(folder);
      run("/usr/bin/git", ["init", "--quiet"], folder);
      run("/usr/bin/git", ["-c", "user.name=fixture", "-c", "user.email=fixture@example.invalid", "commit", "--quiet", "--allow-empty", "-m", "fixture"], folder);
      return folder;
    },
    migrate() {
      const { outcomes } = JSON.parse(run(join(root, "bin", "codex"), ["migrate-rollouts", "--apply", "--json"]));
      assert.deepEqual([...new Set(outcomes.map((each) => each.status))], ["migrated"]);
      return outcomes.length;
    },
    async start() {
      child = spawn(gateway, [], { cwd: root, env, stdio: ["ignore", "pipe", "pipe"] });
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
      own.kill(signal);
      const force = setTimeout(() => own.kill("SIGKILL"), 10_000);
      await exited;
      clearTimeout(force);
    },
    disconnect() { for (const link of links) link.destroy(); },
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
    answer(number, turns) {
      writeFileSync(at("bot", `${number}.part.json`), JSON.stringify({ turns }));
      renameSync(at("bot", `${number}.part.json`), at("bot", `${number}.out.json`));
    },
    /** 이 글이 맥락의 파일에 있는가. */
    stored: (text) => readdirSync(at("akra", "context")).some((name) => readFileSync(at("akra", "context", name)).includes(text)),
    async close() {
      proxy.close();
      world.disconnect();
      await world.stop();
      rmSync(root, { recursive: true, force: true, maxRetries: 5 });
    },
  };
  return world;
}
