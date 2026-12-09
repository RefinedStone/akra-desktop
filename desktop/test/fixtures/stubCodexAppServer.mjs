// Synthetic local `codex` for a real Windows Gateway in Desktop e2e (plan 37 gate 0). It runs no model, opens no
// network connection, and reads no `~/.codex`. The Gateway only waits until the `--listen` path exists, so the
// upstream touches that path and serves WebSocket on a private pipe. Each `app-server proxy` relays stdio to that pipe.
import { appendFileSync, existsSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { createConnection } from "node:net";
import { join } from "node:path";
import { WebSocketServer } from "ws";

/** `root` receives `local-requests.jsonl`; `pipe` is the private pipe name of this run. */
export function runStubCodex(args, { root, pipe }) {
  // Only this test run owns the sentinel and fixture PIDs. An orphaned
  // upstream/proxy exits even if Gateway itself has already exited.
  appendFileSync(join(root, "fixture-processes.jsonl"), String(process.pid) + "\n");
  if (existsSync(join(root, "fixture.stop"))) return;
  const watcher = setInterval(() => {
    if (existsSync(join(root, "fixture.stop"))) process.exit(0);
  }, 100);
  watcher.unref();
  if (args[0] === "--version") {
    console.log("codex-cli 0.171.0");
  } else if (args.includes("--listen")) {
    const address = args[args.indexOf("--listen") + 1];
    if (!address?.startsWith("unix://")) throw new Error(`unexpected listen address ${address}`);
    const server = createServer();
    serve(root, new WebSocketServer({ server }));
    server.listen(pipe, () => writeFileSync(address.slice("unix://".length), ""));
  } else if (args[0] === "app-server" && args[1] === "proxy") {
    const socket = createConnection(pipe);
    socket.once("error", (error) => { console.error(error); process.exitCode = 1; process.stdin.destroy(); });
    socket.once("close", () => process.stdin.destroy());
    process.stdin.pipe(socket).pipe(process.stdout);
  } else {
    // The MCP hub and kernels are lazy; this test never reaches them.
    console.error(`stub codex: unsupported invocation ${JSON.stringify(args)}`);
    process.exitCode = 2;
  }
}

/** An empty local host: no threads, no models. Every other request is an error, and every method is recorded. */
function serve(root, webSockets) {
  const results = {
    initialize: { userAgent: "codex-cli/0.171.0 e2e-stub", codexHome: root, platformFamily: "windows", platformOs: "windows" },
    "thread/list": { data: [], nextCursor: null },
    "model/list": { data: [], nextCursor: null },
    "account/read": { account: null, requiresOpenaiAuth: false },
  };
  webSockets.on("connection", (socket) => socket.on("message", (bytes) => {
    const { id, method } = JSON.parse(String(bytes));
    appendFileSync(join(root, "local-requests.jsonl"), JSON.stringify({ method }) + "\n");
    if (id === undefined || method === undefined) return;
    const reply = method in results ? { result: results[method] } : { error: { code: -32601, message: `stub codex: ${method}` } };
    socket.send(JSON.stringify({ jsonrpc: "2.0", id, ...reply }));
  }));
}
