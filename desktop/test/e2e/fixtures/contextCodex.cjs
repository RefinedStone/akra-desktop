#!/usr/bin/env node
// 실제 Gateway 가 켜는 `codex` 의 자리에 놓는다. 대화의 목록과 기록은 진짜 Codex 가 답하고, 듣는 봇은 여기서 흉내만 낸다: 모델을 부르지 않는다.
// 봇이 받은 글은 `bot/<번호>.in.json` 에 적고, 시험이 `bot/<번호>.out.json` 에 적는 답을 그대로 돌려준다.
const { existsSync, readdirSync, readFileSync, renameSync, writeFileSync } = require("node:fs");
const { join } = require("node:path");
const { pathToFileURL } = require("node:url");

const root = join(__dirname, "..");
const args = process.argv.slice(2);
if (!args.includes("features.shell_tool=false")) {
  const codex = readFileSync(join(root, "bin", "real-codex"), "utf8");
  if (process.platform !== "win32") process.execve(process.execPath, [process.execPath, codex, ...args], process.env);
  // Windows 에는 execve 가 없다. 이 프로세스에서 진짜 시작 글을 읽는다.
  process.argv[1] = codex;
  return void import(pathToFileURL(codex));
}

// 진짜 Codex 처럼 Gateway 가 끈 것만 꺼져 있다고 답한다.
const off = (group) => Object.fromEntries(args.flatMap((arg) => { const [, name] = arg.match(`^${group}\\.(\\w+)=false$`) ?? []; return name ? [[name, false]] : []; }));
const send = (message) => process.stdout.write(`${JSON.stringify(message)}\n`);
const ANSWERS = {
  initialize: () => ({ userAgent: "codex-fixture", platformFamily: "unix", platformOs: "macos" }),
  "account/read": () => ({ account: { type: "chatgpt", email: "fixture@example.invalid", planType: "plus" } }),
  "config/read": () => ({ config: { instructions: null, model_instructions_file: null, mcp_servers: {}, plugins: {}, hooks: null, features: off("features"), skills: off("skills"), web_search: "disabled", model_provider: "openai", chatgpt_base_url: "https://chatgpt.com/backend-api/", openai_base_url: null } }),
  "thread/start": ({ cwd }) => ({ thread: { id: "bot", path: null }, cwd, modelProvider: "openai", approvalPolicy: "never", sandbox: { type: "readOnly", networkAccess: false }, instructionSources: [] }),
  "mcpServerStatus/list": () => ({ data: [], nextCursor: null }),
  "experimentalFeature/list": () => ({ data: Object.keys(off("features")).map((name) => ({ name, enabled: false })), nextCursor: null }),
  "skills/list": ({ cwds: [cwd] }) => ({ data: [{ cwd, skills: [], errors: [] }] }),
  "turn/start": () => ({ turn: { id: "turn", items: [], status: "inProgress" } }),
  "turn/interrupt": () => ({}),
};
const finish = (status) => send({ method: "turn/completed", params: { threadId: "bot", turn: { id: "turn", status, items: [] } } });

function hear({ input: [{ text }] }) {
  const folder = join(root, "bot");
  const number = readdirSync(folder).filter((name) => name.endsWith(".in.json")).length + 1;
  const file = (name) => join(folder, `${number}.${name}.json`);
  writeFileSync(file("part"), text);
  renameSync(file("part"), file("in"));
  const waiting = setInterval(() => {
    if (!existsSync(file("out"))) return;
    clearInterval(waiting);
    const item = { type: "agentMessage", id: "answer", phase: "final_answer", text: readFileSync(file("out"), "utf8") };
    send({ method: "item/completed", params: { threadId: "bot", turnId: "turn", completedAtMs: 1, item } });
    finish("completed");
  }, 20);
}

require("node:readline").createInterface({ input: process.stdin }).on("line", (line) => {
  const { id, method, params } = JSON.parse(line);
  if (id === undefined || !method) return;
  const answer = ANSWERS[method];
  send(answer ? { id, result: answer(params) } : { id, error: { code: -32601, message: `the fixture has no ${method}` } });
  if (method === "turn/start") hear(params);
  if (method === "turn/interrupt") finish("interrupted");
}).on("close", () => process.exit());
