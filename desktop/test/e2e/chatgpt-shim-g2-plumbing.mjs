// plan 37 게이트 2 실행기(`scripts/chatgpt-g2-runner.mjs`)의 배선 시험이다. B1 이후의 `akra-gateway`(AKRA_GATEWAY_BIN)
// 를 임시 AKRA_HOME, 빈 CODEX_HOME, AKRA_CHATGPT_SHIM=1 로 숨겨 띄운다. local 연결에 Desktop driver 가 없으므로 턴마다
// "no local Desktop connection" 으로 실패해야 하고, 아무것도 보내지 않는다. Desktop 대신 빈 node 프로세스를 끄고 다시
// 띄워 끊김 경로를 돌린다. 실제 계정, 실제 app-server, 사용자의 `~/.codex`, `~/.akra`, tunnel home 은 쓰지 않는다.
// Windows 의 Gateway pipe 는 사용자에 묶이므로, 이 사용자의 Gateway 가 돌고 있으면 시작하지 못한다.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";

const gatewayBin = process.env.AKRA_GATEWAY_BIN;
assert.ok(gatewayBin && existsSync(gatewayBin), "AKRA_GATEWAY_BIN must point to an akra-gateway with the B1 shim driver");
const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

const root = mkdtempSync(join(tmpdir(), "g2-"));
for (const dir of ["h", "codex", "profile", "tmp", "tunnel/chat-jobs-v1"]) mkdirSync(join(root, dir), { recursive: true });
// 실행 전부터 있던 작업 기록은 이 실행의 송신으로 세지 않아야 한다.
writeFileSync(join(root, "tunnel", "chat-jobs-v1", "0".repeat(64) + ".json"), JSON.stringify({ requestId: "earlier" }));
const keep = /^(systemroot|windir|systemdrive|comspec|pathext)$/i;
const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => keep.test(key)));
const profile = join(root, "profile");
Object.assign(env, {
  PATH: [dirname(process.execPath), join(process.env.SystemRoot ?? "C:\\Windows", "System32")].join(process.platform === "win32" ? ";" : ":"),
  HOME: profile, USERPROFILE: profile, APPDATA: profile, LOCALAPPDATA: profile, TEMP: join(root, "tmp"), TMP: join(root, "tmp"),
  AKRA_HOME: join(root, "h"), CODEX_HOME: join(root, "codex"),
});
const gateway = spawn(gatewayBin, [], { cwd: root, env: { ...env, AKRA_CHATGPT_SHIM: "1" }, windowsHide: true, stdio: ["ignore", "pipe", "pipe"] });
const gatewayLog = [];
gateway.stderr.on("data", (chunk) => gatewayLog.push(String(chunk)));

const failures = [];
const check = (name, ok, detail = "") => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${!ok && detail ? ` | ${detail}` : ""}`);
  if (!ok) failures.push(name);
};

try {
  const lines = createInterface({ input: gateway.stdout });
  const exited = once(gateway, "exit").then(([code]) => { throw new Error(`Gateway exited (${code}): ${gatewayLog.join("").slice(-2000)}`); });
  exited.catch(() => {});
  const [line] = await Promise.race([once(lines, "line", { signal: AbortSignal.timeout(60_000) }), exited]);
  const endpoint = /^akra-gateway listening on (.+)$/.exec(line)?.[1];
  assert.ok(endpoint, `unexpected Gateway line: ${line}`);

  const out = join(root, "out");
  const runner = spawn(process.execPath, [
    join(desktopDir, "scripts", "chatgpt-g2-runner.mjs"), "--endpoint", endpoint, "--approved-on", "2026-12-05", "--out", out,
    "--turns", "3", "--per-thread", "2", "--tunnel-home", join(root, "tunnel"),
    "--desktop", JSON.stringify([process.execPath, "-e", "setInterval(() => {}, 1000)"]),
    "--recover-turn", "2", "--recover-after-ms", "0", "--gap-ms", "0", "--max-consecutive-failures", "0", "--desktop-warmup-ms", "0",
  ], { cwd: desktopDir, env: { ...env, AKRA_TUNNEL_HOME: "" }, windowsHide: true, stdio: ["ignore", "pipe", "pipe"] });
  const output = [];
  runner.stdout.on("data", (chunk) => output.push(String(chunk)));
  runner.stderr.on("data", (chunk) => output.push(String(chunk)));
  const [code] = await once(runner, "exit", { signal: AbortSignal.timeout(120_000) });
  check("the runner finishes", code === 0, output.join(""));

  const summary = JSON.parse(readFileSync(join(out, "g2-result.json"), "utf8"));
  const markdown = readFileSync(join(out, "g2-result.md"), "utf8");
  check("every planned turn ran", summary.turns === 3 && summary.rows.length === 3, JSON.stringify(summary.rows.map((row) => row.status)));
  check("each turn failed without a local driver",
    summary.rows.every((row) => row.status === "failed" && /no local Desktop connection/.test(row.error) && !row.agentMessage && !row.success),
    JSON.stringify(summary.rows.map((row) => row.error)));
  check("new chats and continuations follow the plan", summary.rows.map((row) => `${row.conversation}${row.newChat ? "n" : "c"}`).join() === "1n,1c,2n");
  check("the thread status goes active then systemError", summary.rows.every((row) => row.threadStatuses.join() === "active,systemError"),
    JSON.stringify(summary.rows.map((row) => row.threadStatuses)));
  check("nothing was sent: no job records and no duplicates",
    summary.rows.every((row) => row.job === null && row.duplicateSends === 0) && summary.unattributedJobRecords === 0 && summary.criteria.duplicateSends.pass);
  check("the Desktop process restarts once on the recovery turn, and a failed turn is not a recovery",
    summary.desktopRestarts === 1 && !!summary.rows[1].disconnect && summary.criteria.recoveryAfterDisconnect.value === 0);
  check("the gate fails on success and recovery", !summary.pass && !summary.criteria.success.pass && !summary.criteria.recoveryAfterDisconnect.pass);
  check("the Markdown has one row per turn", markdown.split("\n").filter((row) => /^\| \d+ \| /.test(row)).length === 3, markdown);
  const files = JSON.stringify(summary) + markdown;
  check("the result has no IDs, URLs, or prompts", !/chatgpt-(thread|turn|item)-|[0-9a-f]{32}|https?:\/\/|무지개/.test(files));
} catch (error) {
  check(`flow finished without error (${String(error).split("\n")[0]})`, false);
} finally {
  if (gateway.exitCode === null && gateway.signalCode === null) {
    const exit = once(gateway, "exit");
    if (process.platform === "win32") spawnSync("taskkill.exe", ["/PID", String(gateway.pid), "/T", "/F"], { windowsHide: true, timeout: 10_000 });
    else gateway.kill("SIGKILL");
    await exit;
  }
  try { rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }); }
  catch (error) { check("temporary directory cleanup", false, String(error)); }
}
process.exit(failures.length === 0 ? 0 : 1);
