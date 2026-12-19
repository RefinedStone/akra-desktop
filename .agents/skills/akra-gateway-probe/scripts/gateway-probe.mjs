#!/usr/bin/env node
// Starts a real akra-gateway in a short temporary AKRA_HOME, attaches to the kernel of one workspace, runs read-only
// kernel queries, prints one JSON object, then stops the Gateway and removes the home (plan 46 §6.3).
// It sends no command and no model turn, and it does not touch the user's ~/.akra.
// Usage: node .agents/skills/akra-gateway-probe/scripts/gateway-probe.mjs [--workspace <dir>] [--query <type>]...
//          [--gateway <binary>] [--wait-ms <ms>] [--keep]
// Exit 0 every request answered, 2 a request failed, 1 the probe could not run.
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, realpathSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { connect } from "node:net";
import { constants } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const DEFAULT_QUERIES = ["parallel", "planning"];
const START_TIMEOUT_MS = 60_000;

export function parseArgs(argv, root) {
  const options = { workspace: root, gateway: join(root, "target/debug/akra-gateway"), queries: [], waitMs: 2_000, keep: false };
  // Attach waits for the app-server upstream (up to 30 s in the Gateway session) and then the kernel, so it gets more time.
  Object.assign(options, { openTimeoutMs: 10_000, attachTimeoutMs: 90_000, requestTimeoutMs: 15_000 });
  for (let index = 0; index < argv.length; index += 1) {
    const value = () => {
      if (argv[index + 1] === undefined) throw new Error(`${argv[index]} needs a value`);
      return argv[++index];
    };
    switch (argv[index]) {
      case "--workspace": options.workspace = resolve(value()); break;
      case "--gateway": options.gateway = resolve(value()); break;
      case "--query": {
        const type = value();
        // Results are keyed by type, so a repeated type would hide the earlier answer.
        if (options.queries.includes(type)) throw new Error(`--query ${type} is given twice`);
        options.queries.push(type);
        break;
      }
      case "--wait-ms": options.waitMs = Number(value()); break;
      case "--keep": options.keep = true; break;
      case "--help": options.help = true; break;
      default: throw new Error(`unknown option ${argv[index]}`);
    }
  }
  if (!options.queries.length) options.queries = DEFAULT_QUERIES;
  return options;
}

/**
 * A short real path for AKRA_HOME. The browser broker fails on a long socket path ("private IPC path is too long"),
 * and the Gateway refuses a home behind a symbolic link ("provider profile owner is unavailable").
 */
export function shortHome() {
  return realpathSync(mkdtempSync("/tmp/ak."));
}

function loadWebSocket(root) {
  try {
    return createRequire(join(root, "desktop/package.json"))("ws");
  } catch {
    throw new Error("the ws package is missing. Fix: cd desktop && npm ci");
  }
}

function startGateway(gateway, home) {
  const child = spawn(gateway, [], { env: { ...process.env, AKRA_HOME: home }, stdio: ["ignore", "pipe", "pipe"] });
  let log = "";
  const listening = new Promise((resolveStart, rejectStart) => {
    const timer = setTimeout(() => rejectStart(new Error(`the Gateway did not print "listening" in ${START_TIMEOUT_MS} ms`)), START_TIMEOUT_MS);
    const read = (chunk) => {
      log += chunk;
      if (/akra-gateway listening on /.test(log)) { clearTimeout(timer); resolveStart(); }
      if (/another akra-gateway is already running/.test(log)) {
        clearTimeout(timer);
        rejectStart(new Error("another akra-gateway uses this home. Fix: stop the earlier probe Gateway (pgrep -fl akra-gateway)"));
      }
    };
    child.stdout.on("data", read);
    child.stderr.on("data", read);
    child.on("error", (error) => {
      clearTimeout(timer);
      rejectStart(error.code === "ENOENT" ? new Error(`${gateway} does not exist. Fix: cargo build --bin akra-gateway`) : error);
    });
    child.on("exit", (code) => { clearTimeout(timer); rejectStart(new Error(`the Gateway exited with ${code}:\n${log.slice(-2000)}`)); });
  });
  return { child, listening, log: () => log };
}

function openRpc(WebSocket, endpoint, openTimeoutMs) {
  const socket = new WebSocket("ws://localhost/", { createConnection: () => connect(endpoint), perMessageDeflate: false });
  const pending = new Map();
  let sequence = 0;
  socket.on("message", (data) => {
    const message = JSON.parse(String(data));
    const finish = pending.get(message.id);
    if (finish) { pending.delete(message.id); finish(message); }
  });
  const opened = new Promise((resolveOpen, rejectOpen) => {
    const timer = setTimeout(() => {
      rejectOpen(new Error(`the Gateway did not accept the WebSocket in ${openTimeoutMs} ms`));
      socket.terminate();
    }, openTimeoutMs);
    socket.once("open", () => { clearTimeout(timer); resolveOpen(); });
    socket.on("error", (error) => { clearTimeout(timer); rejectOpen(error); });
  });
  const request = (method, params, timeoutMs) => new Promise((resolveRequest) => {
    const id = `gateway-probe-${++sequence}`;
    const timer = setTimeout(() => { pending.delete(id); resolveRequest({ error: { message: `no answer in ${timeoutMs} ms` } }); }, timeoutMs);
    pending.set(id, (message) => { clearTimeout(timer); resolveRequest(message); });
    socket.send(JSON.stringify({ jsonrpc: "2.0", id, method, params }));
  });
  return { opened, request, close: () => socket.close() };
}

function stop(child) {
  if (child.exitCode !== null || child.signalCode !== null) return Promise.resolve();
  return new Promise((resolveStop) => {
    const force = setTimeout(() => child.kill("SIGKILL"), 5_000);
    child.once("exit", () => { clearTimeout(force); resolveStop(); });
    child.kill("SIGTERM");
  });
}

const answer = (message) => (message.error ? { ok: false, error: message.error } : { ok: true, result: message.result });

export async function probe(options, root) {
  if (process.platform === "win32") throw new Error("POSIX only: on Windows the Gateway listens on a named pipe, not run/gateway.sock");
  const WebSocket = loadWebSocket(root);
  const home = shortHome();
  const gateway = startGateway(options.gateway, home);
  let rpc;
  let cleaning;
  // Runs once, from the finally block or from a signal: stop the Gateway, then remove the home.
  const cleanup = () => (cleaning ??= (async () => {
    rpc?.close();
    await stop(gateway.child);
    if (!options.keep) rmSync(home, { recursive: true, force: true });
  })());
  // Node exits on SIGINT or SIGTERM without the finally block, so an agent cancel or a time limit would leave both behind.
  const onSignal = (signal) => { cleanup().finally(() => process.exit(128 + constants.signals[signal])); };
  process.once("SIGINT", onSignal);
  process.once("SIGTERM", onSignal);
  try {
    await gateway.listening;
    rpc = openRpc(WebSocket, join(home, "run/gateway.sock"), options.openTimeoutMs);
    await rpc.opened;
    const attachParams = { workspace: options.workspace, client_name: "akra-gateway-probe" };
    const attach = answer(await rpc.request("akra/kernel/attach", attachParams, options.attachTimeoutMs));
    const queries = {};
    if (attach.ok) {
      await new Promise((wait) => setTimeout(wait, options.waitMs));
      for (const type of options.queries) {
        queries[type] = answer(await rpc.request("akra/kernel/query", { query: { type } }, options.requestTimeoutMs));
      }
    }
    const ok = attach.ok && Object.values(queries).every((query) => query.ok);
    return { ok, home: options.keep ? home : null, workspace: options.workspace, attach, queries };
  } catch (error) {
    error.message += `\nGateway log:\n${gateway.log().slice(-2000)}`;
    throw error;
  } finally {
    process.off("SIGINT", onSignal);
    process.off("SIGTERM", onSignal);
    await cleanup();
  }
}

async function main(argv) {
  const root = execFileSync("git", ["rev-parse", "--show-toplevel"], { encoding: "utf8" }).trim();
  const options = parseArgs(argv, root);
  if (options.help) {
    console.log("Usage: node .agents/skills/akra-gateway-probe/scripts/gateway-probe.mjs [--workspace <dir>] [--query <type>]... [--gateway <binary>] [--wait-ms <ms>] [--keep]");
    return 0;
  }
  const result = await probe(options, root);
  console.log(JSON.stringify(result, null, 2));
  return result.ok ? 0 : 2;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).then((code) => { process.exitCode = code; }, (error) => {
    console.error(`gateway-probe: ${error.message}`);
    process.exitCode = 1;
  });
}
