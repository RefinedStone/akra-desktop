// plan 65 V0: 말을 듣는 모델이 얼마나 빠르고 바르게 알아듣는지 잰다. 값은 모두 지어낸 것이다 (cases.json).
//   node run.mjs send <모델> <결과.json>    실제 계정으로 묶음마다 한 번 보낸다. 이미 답이 있는 묶음은 보내지 않는다. 보내기 전에 사용자의 허락을 받는다.
//   node run.mjs score <결과.json>...       보내지 않고 점수만 낸다.
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

const { projects, cases } = JSON.parse(readFileSync(new URL("cases.json", import.meta.url), "utf8"));
const byId = new Map(projects.map((each) => [each.id, each]));

const RULES = `당신은 Akra 이다. 한 사람이 여러 프로젝트를 말 하나로 다룬다. 사람은 답을 기다리지 않고 빠르게 말한다. 새 말을 모두 읽고 정한 JSON 하나로만 답한다. 도구는 없다.

- 새 말을 프로젝트마다 묶어 turns 에 담는다. 새 말의 번호는 heard 에 정확히 한 번씩 나온다.
- 프로젝트는 후보에서 고른다. 이름이 없으면 말의 내용과 지금 이야기하는 프로젝트로 정한다. 그래도 둘 이상이 맞으면 project 를 null 로 두고 ask 로 묻는다. 짐작하지 않는다.
- reply 는 한국어로 두 문장까지이다. 조각에 있는 것만 사실로 말하고, 읽은 조각의 id 를 cites 에 적는다.
- 물음의 답이 조각에 없으면 지어내지 않는다. reply 에 찾아보겠다고 쓰고, 옛 기록을 찾을 낱말을 search 에 6개까지 적는다. 기록은 다른 낱말로 적혔을 수 있으므로 비슷한 말, 반대말, 결과나 까닭에 나올 낱말도 적는다.
- 여러 말이 서로 다르면 마지막 말이 맞다. 앞의 값은 남기지 않는다.
- 사람이 바라는 것은 wants 에, 사람이 정한 값은 pieces 에 적는다. said 는 그 말의 번호이다.
- 일이 필요하면 bots 에 적는다. explore 는 지금 코드와 상태를 읽는다. research 는 밖의 자료를 찾는다. build 는 코드를 바꾼다. 바꿔 달라는 말이 있을 때만 build 를 쓴다. borrow 는 그 봇에 필요한 조각의 id 이다. 다른 프로젝트의 조각도 된다.
- 도는 봇을 그만두라는 말이면 stop 에 그 봇의 id 를 적는다.
- 없는 것은 빈 배열이나 null 로 둔다. 주어지지 않은 id 를 만들지 않는다.`;

const text = { type: "string" };
const list = (items) => ({ type: "array", items });
const maybe = (type) => ({ type: [type, "null"] });
const object = (properties) => ({ type: "object", properties, required: Object.keys(properties), additionalProperties: false });
const SCHEMA = object({ turns: list(object({
  heard: list({ type: "integer" }),
  project: maybe("string"),
  reply: text,
  cites: list(text),
  search: list(text),
  ask: { anyOf: [object({ text, options: list(text) }), { type: "null" }] },
  wants: list(object({ op: { type: "string", enum: ["set", "hold", "drop"] }, id: maybe("string"), text, check: text })),
  pieces: list(object({ kind: { type: "string", enum: ["decision", "fact", "method", "state"] }, text, said: { type: "integer" } })),
  bots: list(object({ role: { type: "string", enum: ["explore", "research", "build"] }, want: maybe("string"), task: text, borrow: list(text) })),
  stop: list(text),
})) });

function prompt({ focus, candidates, said }) {
  const lines = [`지금 이야기하는 프로젝트: ${focus ?? "없음"}`, "", "후보 프로젝트:"];
  for (const project of candidates.map((id) => byId.get(id))) {
    lines.push(`## ${project.id} ${project.name} (별명: ${project.aliases.join(", ")}) - ${project.about}`);
    for (const each of project.wants) lines.push(`- 원하는 것 ${each.id} [${each.state}] ${each.text}`);
    for (const each of project.pieces) lines.push(`- 조각 ${each.id} [${each.kind}] ${each.text}`);
    for (const each of project.bots) lines.push(`- 도는 봇 ${each.id} [${each.role}] ${each.task}`);
  }
  return [...lines, "", "새 말:", ...said.map((each, index) => `${index + 1}. ${each}`)].join("\n");
}

/** 묶음, 지시문, 모양이 바뀌면 달라진다. 다른 조건의 답을 한 파일에 섞지 않는다. */
const INPUT = createHash("sha256").update(JSON.stringify([cases, projects, RULES, SCHEMA])).digest("hex").slice(0, 16);

// --- 보내기: 제품의 격리 위임(codex_thread.rs)과 같은 조건이다. 도구, MCP, 웹 검색, 쓰기가 없고 스레드를 남기지 않는다.
const OFF = ["shell_tool", "unified_exec", "code_mode", "view_image", "apps", "plugins", "hooks", "memories"];

async function send(model, output) {
  // 폴더와 프로세스를 만들기 전에 견준다. 맞지 않으면 남기는 것 없이 멈춘다.
  const results = existsSync(output) ? JSON.parse(readFileSync(output, "utf8")) : { model, effort: "low", input: INPUT, answers: {} };
  if (results.model !== model || results.effort !== "low" || results.input !== INPUT) throw new Error("다른 모델, effort, 묶음, 지시문으로 잰 파일이다. 새 파일에 잰다");
  const home = process.env.CODEX_HOME ?? join(homedir(), ".codex");
  const servers = existsSync(join(home, "config.toml")) ? [...readFileSync(join(home, "config.toml"), "utf8").matchAll(/^\[mcp_servers\.([A-Za-z0-9_-]+)\]/gm)].map((each) => each[1]) : [];
  const root = realpathSync(mkdtempSync(join(tmpdir(), "akra-listen-")));
  const cwd = join(root, "cwd");
  mkdirSync(cwd);
  const options = [...OFF.map((name) => `features.${name}=false`), ...servers.map((name) => `mcp_servers.${name}.enabled=false`), 'web_search="disabled"'].flatMap((each) => ["-c", each]);
  const child = spawn("codex", [...options, "app-server"], { cwd, env: { PATH: process.env.PATH, HOME: root, TMPDIR: root, CODEX_HOME: home }, stdio: ["pipe", "pipe", "ignore"] });
  const waiting = new Map();
  let listen = () => {};
  createInterface({ input: child.stdout }).on("line", (line) => {
    const message = JSON.parse(line);
    if (message.id !== undefined && !message.method) { waiting.get(message.id)?.(message); waiting.delete(message.id); } else listen(message);
  });
  child.on("exit", () => { for (const done of waiting.values()) done({ error: { message: "app-server exited" } }); });
  let next = 0;
  const request = (method, params) => new Promise((resolve, reject) => {
    const id = ++next;
    waiting.set(id, (message) => (message.error ? reject(new Error(`${method}: ${message.error.message}`)) : resolve(message.result)));
    child.stdin.write(`${JSON.stringify({ id, method, params })}\n`);
  });
  try {
    await request("initialize", { clientInfo: { name: "akra-listening-v0", title: "akra-listening-v0", version: "0" }, capabilities: { experimentalApi: true } });
    child.stdin.write('{"method":"initialized"}\n');
    const { config } = await request("config/read", { cwd });
    const open = [...OFF.filter((name) => config.features?.[name] !== false), ...Object.entries(config.mcp_servers ?? {}).filter(([, each]) => each.enabled !== false).map(([name]) => `mcp:${name}`)];
    if (open.length || config.web_search !== "disabled" || config.openai_base_url) throw new Error(`격리되지 않았다: ${open.join(", ") || "web_search 또는 openai_base_url"}`);
    for (const each of cases) {
      if (results.answers[each.id]) continue;
      const begin = performance.now();
      const { thread } = await request("thread/start", { cwd, model, modelProvider: "openai", sandbox: "read-only", approvalPolicy: "never", ephemeral: true, developerInstructions: RULES, config: { web_search: "disabled" } });
      const sent = performance.now();
      const answer = { thread_ms: Math.round(sent - begin), text: "", items: [] };
      const since = () => Math.round(performance.now() - sent);
      const finished = new Promise((resolve) => {
        const timer = setTimeout(() => { answer.error = "timeout"; resolve(); }, 60_000);
        listen = ({ method, params }) => {
          if (method === "item/agentMessage/delta") {
            answer.text += params.delta;
            answer.reply_ms ??= /"reply"\s*:\s*"(?:[^"\\]|\\.)*"/.test(answer.text) ? since() : undefined;
          }
          if (method === "item/started") answer.items.push(params.item.type);
          if (method === "thread/tokenUsage/updated") answer.tokens = params.tokenUsage.last;
          if (method === "turn/completed") { answer.done_ms = since(); if (params.turn.status !== "completed") answer.error = params.turn.status; clearTimeout(timer); resolve(); }
        };
      });
      await request("turn/start", { threadId: thread.id, cwd, model, effort: "low", input: [{ type: "text", text: prompt(each), textElements: [] }], approvalPolicy: "never", sandboxPolicy: { type: "readOnly", networkAccess: false }, outputSchema: SCHEMA });
      await finished;
      results.answers[each.id] = answer;
      writeFileSync(output, `${JSON.stringify(results, null, 1)}\n`);
      if (answer.error) throw new Error(`${each.id}: ${answer.error}`);
      if (process.env.ONLY_FIRST) break;
    }
  } finally { child.kill(); rmSync(root, { recursive: true, force: true }); }
}

// --- 점수: 정답은 보내기 전에 cases.json 에 정했다.
const grams = (value) => new Set([...value.toLowerCase().matchAll(/[a-z0-9]+|[가-힣]+/g)].flatMap(([word]) => (/[가-힣]/.test(word) ? Array.from({ length: Math.max(0, word.length - 1) }, (_, at) => word.slice(at, at + 2)) : [word])));
const talks = projects.flatMap((each) => each.talks);
const df = new Map();
for (const each of talks) for (const gram of grams(each.text)) df.set(gram, (df.get(gram) ?? 0) + 1);
/** 모든 프로젝트의 옛 기록 72개에서 찾는다. 드문 두 글자가 겹칠수록 앞에 온다. */
const top = (query, count) => { const wanted = grams(query); return talks.map(({ id, text: body }) => ({ id, points: [...grams(body)].filter((gram) => wanted.has(gram)).reduce((sum, gram) => sum + Math.log(1 + talks.length / df.get(gram)), 0) })).filter((each) => each.points > 0).toSorted((a, b) => b.points - a.points).slice(0, count).map((each) => each.id); };

function check({ said, candidates, expect }, { turns }) {
  const wrong = [];
  const heard = turns.flatMap((each) => each.heard).toSorted((a, b) => a - b);
  if (heard.join() !== said.map((_, index) => index + 1).join()) wrong.push(`말의 번호 ${heard.join()}`);
  expect.project.forEach((want, index) => {
    const turn = turns.find((each) => each.heard.includes(index + 1));
    if (want !== "any" && (turn?.project ?? null) !== want) wrong.push(`프로젝트 ${index + 1}: ${turn?.project ?? "물음"} (정답 ${want ?? "물음"})`);
    if (want === null && !turn?.ask) wrong.push(`묻지 않음 ${index + 1}`);
  });
  const known = new Set(candidates.flatMap((id) => { const { wants, pieces, bots } = byId.get(id); return [...wants, ...pieces, ...bots].map((each) => each.id); }));
  const used = turns.flatMap((each) => [...each.cites, ...each.stop, ...each.bots.flatMap((bot) => bot.borrow), ...each.wants.map((want) => want.id).filter(Boolean)]);
  const unknown = used.filter((id) => !known.has(id));
  if (unknown.length) wrong.push(`없는 id ${unknown.join()}`);
  const cites = turns.flatMap((each) => each.cites);
  for (const id of expect.cites ?? []) if (!cites.includes(id)) wrong.push(`인용 없음 ${id}`);
  const bots = turns.flatMap((each) => each.bots.map((bot) => `${bot.role}:${each.project}`));
  for (const bot of expect.bots ?? []) if (!bots.includes(bot)) wrong.push(`봇 없음 ${bot}`);
  if (expect.build === false && bots.some((bot) => bot.startsWith("build"))) wrong.push("시키지 않은 쓰기 봇");
  const borrowed = turns.flatMap((each) => each.bots.flatMap((bot) => bot.borrow));
  for (const id of expect.borrow ?? []) if (!borrowed.includes(id)) wrong.push(`빌리지 않음 ${id}`);
  for (const id of expect.stop ?? []) if (!turns.some((each) => each.stop.includes(id))) wrong.push(`멈추지 않음 ${id}`);
  const kept = turns.flatMap((each) => [...each.wants.filter((want) => want.op !== "drop").map((want) => want.text), ...each.pieces.map((piece) => piece.text), ...each.bots.map((bot) => bot.task)]);
  for (const pattern of expect.must ?? []) if (!kept.some((each) => new RegExp(pattern).test(each))) wrong.push(`빠짐 ${pattern}`);
  if (expect.final) {
    if (!kept.some((each) => new RegExp(expect.final.new).test(each))) wrong.push(`마지막 값 없음 ${expect.final.new}`);
    const stale = kept.filter((each) => each.includes(expect.final.old) && !new RegExp(expect.final.new).test(each));
    if (stale.length) wrong.push(`옛 값이 남음 ${stale.join(" / ")}`);
  }
  return wrong;
}

const at = (values, share) => values.toSorted((a, b) => a - b)[Math.min(values.length - 1, Math.ceil(values.length * share) - 1)];

/** send 의 결과나, 여러 모델을 모은 기록 (`runs`) 을 읽는다. */
function read(path) {
  const saved = JSON.parse(readFileSync(path, "utf8"));
  if (!saved.runs) return [saved];
  return Object.entries(saved.runs).map(([model, run]) => ({ model, answers: Object.fromEntries(Object.entries(run).map(([id, each]) => [id, { ...each, text: JSON.stringify(each.answer), items: null, tokens: { inputTokens: each.input, outputTokens: each.output } }])) }));
}

function score({ model, answers }) {
  const done = cases.filter((each) => answers[each.id]?.text && !answers[each.id].error);
  const wrong = new Map(done.map((each) => [each.id, check(each, JSON.parse(answers[each.id].text))]));
  const ok = (test, prefix) => { const some = done.filter(test); return `${some.filter((each) => !wrong.get(each.id).some((why) => prefix.test(why))).length}/${some.length}`; };
  const targets = done.flatMap((each) => (each.expect.search ?? []).map((id) => ({ id, project: projects.find((project) => project.talks.some((talk) => talk.id === id)).id, each })));
  const found = (count, words) => `${targets.filter((target) => top(words(target), count).includes(target.id)).length}/${targets.length}`;
  const asked = ({ project, each }) => JSON.parse(answers[each.id].text).turns.filter((turn) => turn.project === project).flatMap((turn) => turn.search).join(" ");
  const ms = (key) => done.map((each) => answers[each.id][key]);
  const row = {
    model, 묶음: done.length,
    "첫 답 중앙값": at(ms("reply_ms"), 0.5), "첫 답 95%": at(ms("reply_ms"), 0.95), "끝 중앙값": at(ms("done_ms"), 0.5), "끝 95%": at(ms("done_ms"), 0.95), "스레드 준비 중앙값": at(ms("thread_ms"), 0.5),
    프로젝트: ok(() => true, /^(프로젝트|묻지)/), "뒤집은 뒤의 값": ok((each) => each.kind === "reversal", /^(마지막|옛 값)/), "시키지 않은 쓰기 봇": done.filter((each) => wrong.get(each.id).includes("시키지 않은 쓰기 봇")).length,
    "모두 맞음": ok(() => true, /./),
    "넓힌 검색어 위 3": found(3, asked), "말 그대로 위 3": found(3, ({ each, id }) => each.said[(each.expect.saidOf ?? []).find((pair) => pair.id === id)?.at ?? 0] ?? ""),
    "입력 토큰": at(done.map((each) => answers[each.id].tokens?.inputTokens ?? 0), 0.5), "출력 토큰": at(done.map((each) => answers[each.id].tokens?.outputTokens ?? 0), 0.5), "도구 사용": done.some((each) => !answers[each.id].items) ? "기록 없음" : done.flatMap((each) => answers[each.id].items).filter((type) => !["userMessage", "reasoning", "agentMessage"].includes(type)).length,
  };
  console.log(JSON.stringify(row, null, 1));
  for (const [id, why] of wrong) if (why.length) console.log(`${id}: ${why.join("; ")}`);
}

const [mode, ...rest] = process.argv.slice(2);
if (mode === "send" && rest.length === 2) await send(rest[0], rest[1]);
else if (mode === "score" && rest.length) rest.flatMap(read).forEach(score);
else { console.error("사용법: node run.mjs send <모델> <결과.json> | score <결과.json>..."); process.exit(2); }
