// plan 37 게이트 2 (#3213) 실측 실행기. 실행 중인 Gateway 의 ChatGPT PoC host(`chatgpt-poc`)에 JSON-RPC 로만 말한다.
// 정해진 짧은 글 턴을 차례로 한 번씩 보내고 (다시 보내지 않는다), 턴마다 상태, 시간, 실패 이유, 답 출처, thread 상태,
// agentMessage 도착을 적는다. tunnel home 의 driver 작업 기록(`chat-jobs-v1`)은 읽기만 한다. 결과 JSON 과 Markdown 에는
// 대화 내용, ID, URL, 계정 정보를 넣지 않는다. 사용법: docs/validation/plan37-g2-real-turns.md
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { connect } from "node:net";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseArgs } from "node:util";

import WebSocket from "ws";

export const POC_HOST = "chatgpt-poc";
const sha256 = (text) => createHash("sha256").update(text).digest("hex");
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

// 도구가 필요 없는 짧은 글이다. 대화마다 첫 글은 새 대화이고, 나머지는 앞 답을 잇는다.
export const PROMPTS = [
  "한 문장으로 답해 주세요: 무지개의 색은 흔히 몇 가지라고 말하나요?",
  "방금 답을 열 단어 이내로 줄여 주세요.",
  "그 색 가운데 하나만 골라 이름을 말해 주세요.",
  "그 색을 영어 한 단어로 써 주세요.",
  "지금까지의 대화를 한 문장으로 요약해 주세요.",
  "한 문장으로 답해 주세요: 일주일은 며칠인가요?",
  "그 숫자를 두 배로 하면 얼마인가요? 숫자만 써 주세요.",
  "그 숫자를 로마 숫자로 써 주세요.",
  "방금 쓴 로마 숫자의 글자 수를 말해 주세요.",
  "지금까지의 대화를 한 문장으로 요약해 주세요.",
  "한 문장으로 답해 주세요: 물이 어는 온도는 섭씨 몇 도인가요?",
  "그 온도를 화씨로 바꾸면 몇 도인가요? 숫자만 써 주세요.",
  "그 두 온도의 차이를 숫자만 써 주세요.",
  "그 숫자가 짝수인지 홀수인지 한 단어로 답해 주세요.",
  "지금까지의 대화를 한 문장으로 요약해 주세요.",
  "한 문장으로 답해 주세요: 삼각형의 변은 몇 개인가요?",
  "사각형과 비교해 변이 몇 개 적은지 숫자만 써 주세요.",
  "오각형의 변의 수를 숫자만 써 주세요.",
  "세 도형의 변의 수를 모두 더한 값을 숫자만 써 주세요.",
  "지금까지의 대화를 한 문장으로 요약해 주세요.",
];

// 모델과 effort 를 섞는다 (#3213). 빈 칸은 shim 의 기본값이다. Pro 는 도구 없는 턴에만 쓴다 (Q-37-6).
const CHOICES = [
  {},
  { model: "chatgpt-thinking", effort: "low" },
  { model: "chatgpt-thinking", effort: "medium" },
  { model: "chatgpt-thinking", effort: "high" },
  { model: "chatgpt-pro" },
];

/** 턴의 차례: `perThread` 턴마다 새 대화이다. */
export function turnPlan(turns, perThread) {
  return Array.from({ length: turns }, (_, index) => ({
    index: index + 1,
    conversation: Math.floor(index / perThread) + 1,
    newChat: index % perThread === 0,
    prompt: PROMPTS[index % PROMPTS.length],
    ...CHOICES[index % CHOICES.length],
  }));
}

/** 결과에 남길 글에서 URL, ID, 메일 주소를 지운다. */
export function redact(text) {
  if (typeof text !== "string") return text;
  return text
    .replace(/https?:\/\/\S+/gi, "<url>")
    .replace(/[\w.+-]+@[\w-]+\.[\w.-]+/g, "<email>")
    .replace(/\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/gi, "<id>")
    .replace(/\b[\w-]*[0-9a-f]{16,}\b/gi, "<id>")
    .slice(0, 300);
}

const SENT = new Set(["host_acknowledged", "message_observed", "progress_observed"]);

/** core 의 작업 기록 하나를 읽는다 (읽기만). 내용과 URL 은 옮기지 않는다. 없으면 null 이다. */
export function readJobRecord(tunnelHome, requestId) {
  const file = join(tunnelHome, "chat-jobs-v1", sha256(requestId) + ".json");
  let record;
  try {
    record = JSON.parse(readFileSync(file, "utf8"));
  } catch (error) {
    if (error.code === "ENOENT") return null;
    return { invalid: redact(String(error.message ?? error)) };
  }
  if (record?.requestId !== requestId) return { invalid: "requestId mismatch" };
  const history = record.approvalHistory ?? (record.approval ? [record.approval] : []);
  return {
    mtimeMs: statSync(file).mtimeMs,
    delivery: record.delivery,
    phase: record.phase,
    ...(record.reason && { reason: redact(String(record.reason)) }),
    evidence: record.evidence,
    recovery: record.recovery,
    resumes: record.resumes,
    stayClicked: record.stayClicked === true,
    approvalCards: history.length,
    approvalClicks: history.filter((entry) => entry?.clicked).length,
  };
}

/** 작업 기록 파일 이름(요청 id 의 SHA-256)이다. 디렉터리가 없으면 빈 집합이다. */
export function jobFiles(tunnelHome) {
  try {
    return new Set(readdirSync(join(tunnelHome, "chat-jobs-v1")).filter((name) => name.endsWith(".json") && !name.startsWith(".")));
  } catch (error) {
    if (error.code === "ENOENT") return new Set();
    throw error;
  }
}

/** 턴 결과를 합쳐 게이트 2 기준을 판정한다. */
export function summarize(rows, meta) {
  const success = rows.filter((row) => row.success).length;
  const minSuccess = Math.ceil(meta.plannedTurns * 0.9);
  const duplicates = rows.reduce((sum, row) => sum + row.duplicateSends, 0) + meta.unattributedJobRecords;
  // 송신이 확인되기 전에 끊은 턴은 회수가 아니다.
  const recoveries = rows.filter((row) => row.disconnect === "duringTurn" && row.success && row.observedAfterRestart !== false
    && (meta.duplicateEvidence !== "jobRecords" || row.sentBeforeDisconnect === true)).length;
  const approvalClicks = rows.reduce((sum, row) => sum + (row.job?.approvalClicks ?? 0), 0);
  const criteria = {
    success: { value: success, need: `>= ${minSuccess}`, pass: rows.length === meta.plannedTurns && success >= minSuccess },
    duplicateSends: { value: duplicates, need: "0", pass: duplicates === 0 && meta.duplicateEvidence === "jobRecords" },
    recoveryAfterDisconnect: { value: recoveries, need: ">= 1", pass: recoveries >= 1 },
    approvalClicks: { value: approvalClicks, need: "0", pass: approvalClicks === 0 },
  };
  return {
    ...meta,
    turns: rows.length,
    criteria,
    pass: Object.values(criteria).every((criterion) => criterion.pass),
    b8: {
      handoffTurns: rows.filter((row) => row.handoffSeen).map((row) => row.index),
      stayClicks: rows.filter((row) => row.job?.stayClicked).length,
      stallsWithoutCard: rows.filter((row) => row.stallWithoutCard).map((row) => row.index),
      approvalCardTurns: rows.filter((row) => (row.job?.approvalCards ?? 0) > 0).map((row) => row.index),
    },
    rows,
  };
}

const yes = (value) => (value ? "예" : "아니오");

/** 기록 양식 (docs/validation/plan37-g2-real-turns.md) 과 같은 표이다. */
export function renderMarkdown(summary) {
  const lines = [
    `# plan 37 게이트 2 실측 결과 (${summary.date})`,
    "",
    `- 판정: **${summary.pass ? "통과" : "미통과"}**`,
    `- 사용자 허락: ${summary.approvedOn} · 계획 턴: ${summary.plannedTurns} · 실행 턴: ${summary.turns} · 대화당 턴: ${summary.perThread}`,
    `- 중복 송신 근거: ${summary.duplicateEvidence} · 기록 없는 새 작업: ${summary.unattributedJobRecords}`,
    `- Desktop 재시작: ${summary.desktopRestarts}${summary.stopped ? ` · 중단: ${summary.stopped}` : ""}`,
    "",
    "| 기준 | 값 | 필요 | 결과 |",
    "| --- | --- | --- | --- |",
    ...Object.entries(summary.criteria).map(([name, { value, need, pass }]) => `| ${name} | ${value} | ${need} | ${pass ? "통과" : "미통과"} |`),
    "",
    `B8: Work 카드 턴 [${summary.b8.handoffTurns.join(", ")}] · "Chat에 머무르기" 누름 ${summary.b8.stayClicks} · 카드 없는 멈춤 [${summary.b8.stallsWithoutCard.join(", ")}] · 승인 카드 턴 [${summary.b8.approvalCardTurns.join(", ")}]`,
    "",
    "| # | 대화 | 새/이어 | 모델/effort | 결과 | 초 | 답 출처 | agentMessage | thread 상태 | 송신 기록 | 중복 | 끊김 | Work 카드/머무르기 | 승인 카드/누름 | 실패 이유 |",
    "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |",
    ...summary.rows.map((row) => [
      row.index, row.conversation, row.newChat ? "새" : "이어", `${row.model ?? "기본"}/${row.effort ?? "기본"}`,
      row.status, (row.durationMs / 1000).toFixed(1), row.answerSource ?? "-", yes(row.agentMessage),
      row.threadStatuses.join(" → ") || "-",
      row.job ? `${row.job.delivery}/${row.job.phase}${row.job.resumes ? ` r${row.job.resumes}` : ""}` : "-",
      row.duplicateSends, row.disconnect ?? "-",
      `${yes(row.handoffSeen)}/${row.job?.stayClicked ? 1 : 0}`,
      `${row.job?.approvalCards ?? 0}/${row.job?.approvalClicks ?? 0}`,
      (row.error ?? "").replaceAll("|", "\\|"),
    ].join(" | ")).map((line) => `| ${line} |`),
    "",
    "계정 경고, \"Work에서 계속하기\" 누름 (core 에 누르는 경로가 없다), 화면에서 본 것은 기록 양식에 손으로 적는다.",
    "",
  ];
  return lines.join("\n");
}

/** Gateway 의 한 host 에 붙는 JSON-RPC client 이다. Desktop 의 `gatewayConnection.ts` 와 같은 통로이다. */
class HostClient {
  #socket;
  #next = 1;
  #pending = new Map();
  #listeners = new Set();
  closed;
  isClosed = false;

  static async open(endpoint, host) {
    const client = new HostClient();
    const socket = new WebSocket(`ws://localhost/host/${encodeURIComponent(host)}`, {
      createConnection: () => connect(endpoint), perMessageDeflate: false, maxPayload: 256 * 1024 * 1024,
    });
    client.#socket = socket;
    client.closed = new Promise((done) => socket.on("close", (code) => {
      client.isClosed = true;
      for (const { reject } of client.#pending.values()) reject(new Error(`Gateway connection closed (${code})`));
      done(code);
    }));
    socket.on("message", (data) => client.#receive(String(data)));
    await new Promise((done, fail) => { socket.once("open", done); socket.once("error", fail); });
    await client.request("initialize", { clientInfo: { name: "akra-g2-runner", version: "1" } });
    socket.send(JSON.stringify({ jsonrpc: "2.0", method: "initialized" }));
    return client;
  }

  request(method, params) {
    if (this.isClosed) return Promise.reject(new Error("Gateway connection closed"));
    const id = this.#next++;
    this.#socket.send(JSON.stringify({ jsonrpc: "2.0", id, method, params }));
    return new Promise((resolveResult, reject) => this.#pending.set(id, { resolve: resolveResult, reject }));
  }

  listen(listener) {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  close() {
    this.#socket.close();
  }

  #receive(text) {
    let message;
    try { message = JSON.parse(text); } catch { return; }
    const pending = message.id !== undefined && message.method === undefined && this.#pending.get(message.id);
    if (pending) {
      this.#pending.delete(message.id);
      if (message.error) pending.reject(new Error(message.error.message ?? "request failed"));
      else pending.resolve(message.result);
      return;
    }
    if (message.method) for (const listener of this.#listeners) listener(message);
  }
}

/** 이 실행기가 띄운 Desktop 만 끄고 다시 띄운다. 사용자의 다른 프로세스는 건드리지 않는다. */
class DesktopProcess {
  child;
  restarts = 0;

  constructor(command, env) {
    this.command = command;
    this.env = env;
  }

  start() {
    this.child = spawn(this.command[0], this.command.slice(1), { env: this.env, stdio: "ignore", windowsHide: true });
    this.child.on("error", () => {});
  }

  async stop() {
    const child = this.child;
    if (!child || child.exitCode !== null || child.signalCode !== null) return;
    const exited = new Promise((done) => child.once("exit", done));
    if (process.platform === "win32") spawnSync(join(process.env.SystemRoot ?? "C:\\Windows", "System32", "taskkill.exe"), ["/PID", String(child.pid), "/T", "/F"], { windowsHide: true, timeout: 10_000 });
    else child.kill("SIGKILL");
    await Promise.race([exited, sleep(10_000)]);
  }
}

/** 턴 하나를 보내고 끝날 때까지 본다. 다시 보내지 않는다. */
async function runTurn(client, threadId, step, options) {
  const { tunnelHome, desktop, recover, turnTimeoutMs } = options;
  const statuses = [];
  let turnId;
  let completed;
  let agent;
  const early = [];
  const onMessage = (message) => {
    const params = message.params ?? {};
    if (params.threadId !== threadId) return;
    if (message.method === "thread/status/changed") statuses.push(params.status?.type ?? "unknown");
    if (turnId === undefined) { early.push(message); return; }
    handle(message);
  };
  let starts = 0;
  const handle = (message) => {
    const params = message.params ?? {};
    if (message.method === "turn/started" && params.turn?.id === turnId) starts++;
    if (message.method === "item/completed" && params.turnId === turnId && params.item?.type === "agentMessage") agent = params.item;
    if (message.method === "turn/completed" && params.turn?.id === turnId) completed = params.turn;
  };
  const unlisten = client.listen(onMessage);
  const started = Date.now();
  const row = {
    index: step.index, conversation: step.conversation, newChat: step.newChat, model: step.model, effort: step.effort,
    status: "notStarted", durationMs: 0, agentMessage: false, threadStatuses: statuses, duplicateSends: 0, handoffSeen: false,
  };
  try {
    const response = await client.request("turn/start", {
      threadId, input: [{ type: "text", text: step.prompt, text_elements: [] }],
      ...(step.model && { model: step.model }), ...(step.effort && { effort: step.effort }),
    });
    turnId = response?.turn?.id;
    if (!turnId) throw new Error("turn/start returned no turn id");
    for (const message of early.splice(0)) handle(message);
    let restartedAt;
    let timedOut = false;
    while (!completed) {
      const job = tunnelHome ? readJobRecord(tunnelHome, turnId) : null;
      if (job?.reason === "chat_work_handoff" || job?.stayClicked) row.handoffSeen = true;
      const elapsed = Date.now() - started;
      // 끊김: 보낸 것이 확인된 뒤 이 실행기의 Desktop 을 끄고 다시 띄운다. 시간만 보는 길은 tunnel home 이 없을 때뿐이다.
      if (recover && desktop && restartedAt === undefined && (SENT.has(job?.delivery) || (!tunnelHome && elapsed >= options.recoverAfterMs))) {
        if (tunnelHome) row.sentBeforeDisconnect = true;
        await desktop.stop();
        row.disconnect = completed ? "afterTurn" : "duringTurn";
        await sleep(options.downMs);
        desktop.start();
        desktop.restarts++;
        restartedAt = Date.now();
      }
      if (!timedOut && elapsed >= turnTimeoutMs) {
        // 멈춘 턴은 중지만 요청한다. 다시 보내지 않는다.
        timedOut = true;
        await client.request("turn/interrupt", { threadId, turnId }).catch(() => {});
      }
      if (timedOut && elapsed >= turnTimeoutMs + 120_000) break;
      await Promise.race([sleep(1_000), client.closed]);
      if (client.isClosed && !completed) throw new Error("Gateway connection closed during the turn");
    }
    if (recover && desktop && restartedAt === undefined) {
      // 턴이 끊김 전에 끝났다. 재시작 경로는 그래도 돌리되 회수로 세지 않는다.
      await desktop.stop();
      await sleep(options.downMs);
      desktop.start();
      desktop.restarts++;
      row.disconnect = "afterTurn";
    }
    await sleep(500); // 턴 끝의 thread/status/changed 를 받는다.
    row.status = completed?.status ?? "noCompletion";
    row.durationMs = completed?.durationMs ?? Date.now() - started;
    row.error = redact(completed?.error?.message ?? (completed ? undefined : "no turn/completed within the timeout"));
    row.agentMessage = !!agent;
    row.answerSource = agent?.akraAnswerSource;
    row.answerLength = agent?.text?.length;
    row.answerSha256 = agent?.text ? sha256(agent.text).slice(0, 12) : undefined;
    if (agent?.akraRecordError) row.recordError = redact(agent.akraRecordError);
    row.success = row.status === "completed" && !!agent?.text?.trim();
    row.timedOut = timedOut;
    // 한 턴에 driver 요청 id 는 하나이다: turn/started 가 2번 이상이거나, 턴 동안 다른 id 의 작업 기록이 생기면 중복이다.
    row.duplicateSends = Math.max(0, starts - 1);
    if (tunnelHome) {
      const own = sha256(turnId) + ".json";
      const added = [...jobFiles(tunnelHome)].filter((name) => !options.jobsBefore.has(name) && name !== own);
      for (const name of added) options.counted.add(name);
      row.duplicateSends += added.length;
      row.job = readJobRecord(tunnelHome, turnId);
      if (row.job?.reason === "chat_work_handoff" || row.job?.stayClicked) row.handoffSeen = true;
      if (row.disconnect === "duringTurn") row.observedAfterRestart = (row.job?.mtimeMs ?? 0) >= restartedAt;
    }
    row.stallWithoutCard = timedOut && !row.handoffSeen && !(row.job?.approvalCards > 0);
  } catch (error) {
    row.status = row.status === "notStarted" ? "notStarted" : "error";
    row.error = redact(String(error?.message ?? error));
    row.durationMs = Date.now() - started;
  } finally {
    unlisten();
  }
  return { row, turnId };
}

const LIMIT = /rate_limited|usage_limit|retry after/i;

export async function runG2(options) {
  const plan = turnPlan(options.turns, options.perThread);
  const client = await HostClient.open(options.endpoint, POC_HOST);
  const models = new Set(((await client.request("model/list", {}))?.data ?? []).map((model) => model.id));
  for (const step of plan) {
    if (step.model && !models.has(step.model)) throw new Error(`the shim has no model ${step.model}`);
  }
  const before = options.tunnelHome ? jobFiles(options.tunnelHome) : new Set();
  const desktop = options.desktopCommand ? new DesktopProcess(options.desktopCommand, {
    ...process.env, AKRA_GATEWAY_ENDPOINT: options.endpoint,
    // Desktop 이 쓰는 작업 기록과 이 실행기가 읽는 작업 기록이 같아야 한다.
    ...(options.tunnelHome && { AKRA_TUNNEL_HOME: options.tunnelHome }),
    // 이 Desktop 이 사용자의 Gateway 데몬을 띄우지 않게 한다.
    AKRA_GATEWAY_BIN: join(options.out, "no-gateway-daemon.exe"),
  }) : undefined;
  const rows = [];
  const turnIds = [];
  const counted = new Set();
  let stopped;
  let interrupted = false;
  const onSignal = () => { interrupted = true; };
  process.once("SIGINT", onSignal);
  try {
    if (desktop) {
      desktop.start();
      await sleep(options.desktopWarmupMs);
    }
    let threadId;
    let failures = 0;
    for (const step of plan) {
      if (interrupted) { stopped = "interrupted by the operator"; break; }
      if (client.isClosed) { stopped = "Gateway connection closed"; break; }
      if (step.newChat) {
        // 새 대화를 열지 못하면 멈춘다. 그때까지의 결과는 아래에서 쓴다.
        threadId = await client.request("thread/start", {}).then((result) => result?.thread?.id, (error) => {
          stopped = `thread/start failed: ${redact(String(error?.message ?? error))}`;
        });
        if (!threadId) { stopped ??= "thread/start returned no thread id"; break; }
      }
      const recover = step.index === options.recoverTurn;
      const jobsBefore = options.tunnelHome ? jobFiles(options.tunnelHome) : new Set();
      const { row, turnId } = await runTurn(client, threadId, step, { ...options, desktop, recover, jobsBefore, counted });
      rows.push(row);
      if (turnId) turnIds.push(turnId);
      console.log(`turn ${row.index}/${plan.length}: ${row.status} ${(row.durationMs / 1000).toFixed(1)}s${row.error ? ` (${row.error})` : ""}`);
      failures = row.success ? 0 : failures + 1;
      if (LIMIT.test(row.error ?? "")) { stopped = "usage limit"; break; }
      if (options.maxConsecutiveFailures > 0 && failures >= options.maxConsecutiveFailures) { stopped = `${failures} failures in a row`; break; }
      // 다시 띄운 Desktop 이 local 연결과 페이지를 다시 준비할 시간을 준다.
      await sleep(recover ? Math.max(options.gapMs, options.desktopWarmupMs) : options.gapMs);
    }
  } finally {
    process.off("SIGINT", onSignal);
    await desktop?.stop();
    client.close();
  }
  // 턴 사이에 생긴 작업 기록 가운데 이 실행기의 턴이 아닌 것은 다른 id 로 보낸 송신일 수 있다.
  let unattributedJobRecords = 0;
  if (options.tunnelHome) {
    const expected = new Set(turnIds.map((id) => sha256(id) + ".json"));
    unattributedJobRecords = [...jobFiles(options.tunnelHome)]
      .filter((name) => !before.has(name) && !expected.has(name) && !counted.has(name)).length;
  }
  const summary = summarize(rows, {
    date: new Date().toLocaleDateString("sv-SE"), approvedOn: options.approvedOn, plannedTurns: options.turns,
    perThread: options.perThread, recoverTurn: options.recoverTurn, desktopRestarts: desktop?.restarts ?? 0,
    duplicateEvidence: options.tunnelHome ? "jobRecords" : "gatewayOnly", unattributedJobRecords, ...(stopped && { stopped }),
  });
  mkdirSync(options.out, { recursive: true });
  writeFileSync(join(options.out, "g2-result.json"), JSON.stringify(summary, null, 2) + "\n");
  writeFileSync(join(options.out, "g2-result.md"), renderMarkdown(summary));
  return summary;
}

const USAGE = `usage: node scripts/chatgpt-g2-runner.mjs --endpoint <pipe|socket> --approved-on <YYYY-MM-DD> --out <dir>
  [--turns 20] [--per-thread 5] [--tunnel-home <dir>] [--desktop electron|<json command array>]
  [--recover-turn 3] [--recover-after-ms 20000] [--turn-timeout-ms 900000] [--gap-ms 5000]
  [--max-consecutive-failures 3] [--desktop-warmup-ms 30000]
env: AKRA_GATEWAY_ENDPOINT (endpoint), AKRA_TUNNEL_HOME (tunnel home)`;

export function parseOptions(argv, env = process.env) {
  const { values } = parseArgs({ args: argv, options: Object.fromEntries([
    "endpoint", "approved-on", "out", "turns", "per-thread", "tunnel-home", "desktop", "recover-turn", "recover-after-ms",
    "turn-timeout-ms", "gap-ms", "max-consecutive-failures", "desktop-warmup-ms",
  ].map((name) => [name, { type: "string" }])) });
  const number = (name, fallback) => {
    const value = values[name] === undefined ? fallback : Number(values[name]);
    if (!Number.isSafeInteger(value) || value < 0) throw new Error(`--${name} must be a non-negative integer`);
    return value;
  };
  const endpoint = values.endpoint ?? env.AKRA_GATEWAY_ENDPOINT;
  if (!endpoint) throw new Error("--endpoint or AKRA_GATEWAY_ENDPOINT is required\n" + USAGE);
  // 실제 계정 송신은 사용자 허락 뒤에만 한다 (D-19). 허락한 날짜를 결과에 적는다.
  if (!/^\d{4}-\d{2}-\d{2}$/.test(values["approved-on"] ?? "")) throw new Error("--approved-on <YYYY-MM-DD> (the user's approval date) is required\n" + USAGE);
  if (!values.out) throw new Error("--out is required\n" + USAGE);
  let desktopCommand;
  if (values.desktop === "electron") {
    const desktopDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
    desktopCommand = [createRequire(import.meta.url)("electron"), desktopDir];
  } else if (values.desktop) {
    desktopCommand = JSON.parse(values.desktop);
    if (!Array.isArray(desktopCommand) || !desktopCommand.length || !desktopCommand.every((part) => typeof part === "string")) {
      throw new Error("--desktop must be `electron` or a JSON array of strings");
    }
  }
  const turns = number("turns", 20);
  const perThread = number("per-thread", 5);
  if (turns < 1 || perThread < 1) throw new Error("--turns and --per-thread must be at least 1");
  return {
    endpoint, approvedOn: values["approved-on"], out: resolve(values.out), turns, perThread,
    tunnelHome: values["tunnel-home"] || env.AKRA_TUNNEL_HOME || undefined, desktopCommand,
    recoverTurn: desktopCommand ? number("recover-turn", 3) : 0, recoverAfterMs: number("recover-after-ms", 20_000),
    turnTimeoutMs: number("turn-timeout-ms", 900_000), gapMs: number("gap-ms", 5_000),
    maxConsecutiveFailures: number("max-consecutive-failures", 3), desktopWarmupMs: number("desktop-warmup-ms", 30_000),
    downMs: 3_000,
  };
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try {
    const summary = await runG2(parseOptions(process.argv.slice(2)));
    console.log(`G2 ${summary.pass ? "PASS" : "FAIL"}: ${JSON.stringify(Object.fromEntries(Object.entries(summary.criteria).map(([name, { value }]) => [name, value])))}`);
    process.exit(0);
  } catch (error) {
    console.error(String(error?.message ?? error));
    process.exit(2);
  }
}
