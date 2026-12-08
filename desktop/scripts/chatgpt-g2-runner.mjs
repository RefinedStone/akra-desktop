// plan 37 게이트 2 (#3213) 실측 실행기. 실행 중인 Gateway 의 ChatGPT PoC host(`chatgpt-poc`)에 JSON-RPC 로만 말한다.
// 정해진 짧은 글 턴을 차례로 한 번씩 보내고 (다시 보내지 않는다), 턴마다 상태, 시간, 실패 이유, 답 출처, thread 상태,
// agentMessage 도착을 적는다. tunnel home 의 driver 작업 기록(`chat-jobs-v1`)은 읽기만 한다. 결과 JSON 과 Markdown 에는
// 대화 내용, ID, URL, 계정 정보를 넣지 않는다. 사용법: docs/validation/plan37-g2-real-turns.md
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, readdirSync, readFileSync, lstatSync, realpathSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { connect } from "node:net";
import { dirname, join, resolve, relative, isAbsolute } from "node:path";
import { tmpdir, homedir } from "node:os";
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

// Only allowlisted codes and bounded scalar measurements leave the process.
// Never include raw RPC messages, filesystem paths, opaque account IDs or tokens.
const REASONS = new Set(["login", "cloudflare", "session_expired", "chat_work_handoff",
  "chat_work_handoff_stalled", "approval", "rate_limited", "cooldown", "usage_limit_exceeded",
  "response_error", "message_too_long", "warning", "chat_job_missing", "chat_not_ready",
  "chat_send_not_clicked", "chat_host_busy", "chat_manual_action", "desktop_not_connected",
  "model_unconfirmed", "model_unavailable"]);
const DELIVERY = new Set(["not_sent", "sending", "send_uncertain", "host_acknowledged", "message_observed", "progress_observed"]);
const PHASE = new Set(["unknown", "running", "complete", "stopped", "failed", "blocked", "limited", "disconnected", "load_failed"]);
const EVIDENCE = new Set(["none", "dom"]);
const RECOVERY = new Set(["none", "in_progress", "exhausted"]);
const MODES = new Set(["new", "continue", "temporary"]);
const SENT = new Set(["host_acknowledged", "message_observed", "progress_observed"]);
const THREAD_STATES = new Set(["active", "idle", "systemError", "notLoaded"]);
const SOURCES = new Set(["conversationRecord", "dom"]);
const safeEnum = (value, allowed) => allowed.has(value) ? value : undefined;
const count = value => Number.isSafeInteger(value) && value >= 0 ? value : undefined;
export function redact(text) {
  if (text == null) return undefined;
  if (typeof text !== "string") return "unclassified_error";
  if (/no local Desktop connection/i.test(text)) return "no local Desktop connection; nothing was sent";
  if (/rate_limited|usage_limit|retry after|cooldown/i.test(text)) return "usage_limit";
  // The shim wraps its allowlisted driver reason in a fixed failure summary.
  // Match only the exact contract and return the code, never the raw message.
  const modelReason = /^(?:model_unconfirmed|model_unavailable)$/.exec(text)?.[0]
    ?? /^(?:the ChatGPT page (?:did not send the message|reported a failure|could not be recovered)) \((model_unconfirmed|model_unavailable)\)$/.exec(text)?.[1]
    ?? /^the delegated ChatGPT page is not ready \((model_unconfirmed|model_unavailable)\)\. Nothing was sent\.$/.exec(text)?.[1];
  if (modelReason) return modelReason;
  if (/\brpc_timeout\b/i.test(text)) return "rpc_timeout";
  if (/\brpc_closed\b/i.test(text)) return "rpc_closed";
  if (/\brpc_aborted\b/i.test(text)) return "rpc_aborted";
  if (/^desktop_(spawn_failed|stop_failed|stop_unconfirmed|previous_still_running|lease_unconfirmed)$/.test(text)) return text;
  if (/did not confirm the stop/i.test(text)) return "stop_unconfirmed";
  if (/did not send the message|Nothing was sent/i.test(text)) return "not_sent";
  if (/conversation mapping/i.test(text)) return "conversation_mapping_unconfirmed";
  if (/record.*429|rate.limit/i.test(text)) return "usage_limit";
  return "unclassified_error";
}
const safeReason = value => safeEnum(value, REASONS);
const validChatUrl = value => typeof value === "string" &&
  /^https:\/\/chatgpt\.com\/c\/[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i.test(value);
const validMarker = value => typeof value === "string" &&
  /^\[akra-chat:[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}\]$/i.test(value);

// All file paths are local, operator-selected directories; never follow links or
// consume filenames from a remote response. Verify containment before reading.
function contained(root, name) {
  if (!/^[a-z0-9.-]+$/i.test(name) || name === "." || name === "..") throw new Error("invalid_file_name");
  const path = resolve(root, name);
  if (relative(root, path) !== name) throw new Error("invalid_file_path");
  return path;
}
function regularFile(root, name) {
  const path = contained(root, name);
  const info = lstatSync(path);
  if (!info.isFile() || info.isSymbolicLink() || realpathSync(path) !== path) throw new Error("invalid_record_file");
  return path;
}
function verifiedDir(path) {
  const canonical = realpathSync(path);
  const stat = lstatSync(path);
  const samePath = process.platform === "win32" ? canonical.toLowerCase() === resolve(path).toLowerCase() : canonical === resolve(path);
  if (!stat.isDirectory() || stat.isSymbolicLink() || !samePath) {
    throw new Error("invalid_local_directory");
  }
  return canonical;
}
// Only write below the OS temp root, and never walk through a link/reparse point.
export function prepareOutputDirectory(path) {
  const root = realpathSync(tmpdir());
  const rel = relative(resolve(tmpdir()), resolve(path));
  if (!rel || rel.startsWith("..") || isAbsolute(rel)) throw new Error("output_must_be_under_temp");
  let current = root;
  for (const part of rel.split(/[\\/]/)) {
    if (!/^[a-zA-Z0-9_-][a-zA-Z0-9_.-]{0,80}$/.test(part)) throw new Error("invalid_output_component");
    const next = contained(current, part);
    try { mkdirSync(next, { mode: 0o700 }); } catch (error) { if (error.code !== "EEXIST") throw error; }
    current = verifiedDir(next);
  }
  if (readdirSync(current).length !== 0) throw new Error("output_directory_not_empty");
  return current;
}
function allowedTunnelHome(path) {
  const roots = [tmpdir(), homedir(), process.env.APPDATA, process.env.XDG_CONFIG_HOME].filter(Boolean);
  for (const root of roots) {
    const rel = relative(resolve(root), resolve(path));
    if (!rel || rel.startsWith("..") || isAbsolute(rel)) continue;
    let current = realpathSync(root);
    for (const part of rel.split(/[\\/]/)) current = verifiedDir(resolve(current, part));
    return current;
  }
  throw new Error("tunnel_home_outside_local_roots");
}
function directoryUnder(home, name) {
  const root = verifiedDir(home);
  return verifiedDir(contained(root, name));
}

/** Strict job evidence. The comparison key is only used in memory and is never serialized. */
export function readJobRecord(tunnelHome, requestId) {
  let record;
  try {
    const directory = directoryUnder(tunnelHome, "chat-jobs-v1");
    const file = regularFile(directory, sha256(requestId) + ".json");
    record = JSON.parse(readFileSync(file, "utf8"));
  } catch (error) {
    if (error.code === "ENOENT") return null;
    return { invalid: "job_record_unreadable" };
  }
  if (record?.requestId !== requestId) return { invalid: "requestId mismatch" };
  const history = record.approvalHistory;
  if (!safeEnum(record.delivery, DELIVERY) || !safeEnum(record.phase, PHASE)
      || !safeEnum(record.mode, MODES) || !safeEnum(record.evidence, EVIDENCE)
      || !safeEnum(record.recovery, RECOVERY) || count(record.resumes) === undefined
      || !validMarker(record.marker) || count(record.sendAttempts) === undefined
      || count(record.markerCount) === undefined || count(record.observationCount) === undefined
      || !Array.isArray(history) || history.some(entry => !entry || typeof entry.id !== "string"
          || (entry.clicked !== undefined && typeof entry.clicked !== "boolean"))
      || (record.approval && !history.some(entry => entry.id === record.approval.id))
      || (record.chatUrl !== undefined && !validChatUrl(record.chatUrl))) return { invalid: "job_evidence_invalid" };
  const result = {
    delivery: record.delivery, phase: record.phase, mode: record.mode,
    ...(record.reason !== undefined && { reason: safeReason(record.reason) ?? "unclassified_error" }),
    evidence: record.evidence, recovery: record.recovery, resumes: record.resumes,
    sendAttempts: record.sendAttempts, markerCount: record.markerCount,
    observationCount: record.observationCount, observedGeneration: count(record.observedGeneration),
    stayClicked: record.stayClicked === true,
    approvalCards: history.length, approvalClicks: history.filter(entry => entry.clicked === true).length,
  };
  Object.defineProperties(result, {
    conversationKey: { value: validChatUrl(record.chatUrl) ? sha256(record.chatUrl) : undefined, enumerable: false },
    markerKey: { value: sha256(record.marker), enumerable: false },
  });
  return result;
}

/** Job filenames are hashes, never copied into results. */
export function jobFiles(tunnelHome) {
  try {
    const directory = directoryUnder(tunnelHome, "chat-jobs-v1");
    return new Set(readdirSync(directory).filter(name => /^[a-f0-9]{64}\.json$/.test(name)));
  } catch (error) {
    if (error.code === "ENOENT") return new Set();
    throw error;
  }
}

/** Lease claims are immutable; a new generation owned by the spawned PID is evidence of takeover. */
function readLease(tunnelHome) {
  try {
    const directory = directoryUnder(tunnelHome, "host-lease-v1");
    const files = new Set(readdirSync(directory));
    const generation = Math.max(0, ...[...files].map(name => /^claim-([1-9][0-9]*)$/.exec(name)).filter(Boolean).map(match => Number(match[1])));
    if (!Number.isSafeInteger(generation) || !generation || files.has("released-" + generation)) return null;
    const pid = Number(readFileSync(regularFile(directory, "claim-" + generation), "utf8"));
    return Number.isSafeInteger(pid) && pid > 0 ? { generation, pid } : null;
  } catch { return null; }
}

export function validRowEvidence(row) {
  const job = row.job;
  if (row.identityVerified !== true || row.startCount !== 1 || !job || job.invalid || row.deliveryUnknown || !Number.isSafeInteger(job.approvalClicks)
      || !Number.isSafeInteger(job.approvalCards) || job.approvalClicks < 0 || job.approvalClicks > job.approvalCards
      || count(job.sendAttempts) === undefined || job.sendAttempts > 1 || count(job.markerCount) === undefined || job.markerCount > 1) return false;
  if (job.delivery === "not_sent") return !row.success && job.sendAttempts === 0 && job.markerCount === 0;
  return SENT.has(job.delivery) && job.sendAttempts === 1 && job.markerCount === 1
    && count(job.observationCount) > 0 && count(job.observedGeneration) > 0
    && (!row.success || (job.phase === "complete" && job.evidence === "dom"));
}

export function continuity(row, previousKey, usedKeys) {
  const job = row.job;
  if (!job || job.invalid || !job.conversationKey || !validRowEvidence(row) || !SENT.has(job.delivery)) return false;
  if (row.newChat) return job.mode === "new" && !usedKeys.has(job.conversationKey);
  return job.mode === "continue" && previousKey === job.conversationKey;
}

/** Formal G2 cannot pass on a smoke run or missing evidence. */
export function summarize(rows, meta) {
  const formal = !meta.smoke && meta.plannedTurns === 20 && meta.perThread === 5;
  const success = rows.filter(row => row.success && row.continuityVerified === true && validRowEvidence(row)).length;
  const duplicates = rows.reduce((sum, row) => sum + (row.duplicateSends ?? 0) +
    Math.max(0, (row.job?.sendAttempts ?? 0) - 1) + Math.max(0, (row.job?.markerCount ?? 0) - 1), 0) + meta.unattributedJobRecords;
  const completeEvidence = rows.length === 20 && rows.every(validRowEvidence)
    && rows.every(row => !row.success || row.continuityVerified === true);
  const recoveries = rows.filter(row => row.disconnect === "duringTurn" && row.success && row.continuityVerified
    && validRowEvidence(row) && row.sentBeforeDisconnect === true && row.observedAfterRestart === true).length;
  const approvalClicks = rows.reduce((sum, row) => sum + (row.job?.approvalClicks ?? 0), 0);
  const criteria = {
    formalRun: { value: rows.length, need: "20 turns / 5 per thread, no unconfirmed stop", pass: formal && rows.length === 20 && !meta.stopped },
    success: { value: success, need: ">= 18", pass: formal && rows.length === 20 && success >= 18 },
    evidence: { value: rows.filter(validRowEvidence).length, need: "20", pass: formal && completeEvidence },
    duplicateSends: { value: duplicates, need: "0, with complete evidence", pass: completeEvidence && duplicates === 0 && meta.duplicateEvidence === "jobRecords" },
    recoveryAfterDisconnect: { value: recoveries, need: ">= 1", pass: recoveries >= 1 },
    approvalClicks: { value: approvalClicks, need: "0, with complete evidence", pass: completeEvidence && approvalClicks === 0 },
  };
  const automatedPass = Object.values(criteria).every(criterion => criterion.pass);
  return {
    ...meta, turns: rows.length, criteria, pass: automatedPass,
    gateStatus: meta.smoke ? "smoke" : automatedPass ? "manualReviewRequired" : "failed",
    b8: {
      handoffTurns: rows.filter(row => row.handoffSeen).map(row => row.index),
      stayClicks: rows.filter(row => row.job?.stayClicked).length,
      stallsWithoutCard: rows.filter(row => row.stallWithoutCard).map(row => row.index),
      approvalCardTurns: rows.filter(row => (row.job?.approvalCards ?? 0) > 0).map(row => row.index),
    }, rows,
  };
}

const yes = (value) => (value ? "예" : "아니오");

/** 기록 양식 (docs/validation/plan37-g2-real-turns.md) 과 같은 표이다. */
export function renderMarkdown(summary) {
  const lines = [
    `# plan 37 게이트 2 실측 결과 (${summary.date})`,
    "",
    `- 자동 판정: **${summary.pass ? "통과 (수동 판정 필요)" : "미통과"}** · ${summary.gateStatus}`,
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
    "| # | 대화 | 새/이어 | 모델/effort | 결과 | 초 | 답 출처 | agentMessage | thread 상태 | 송신 기록 | 중복 | 끊김 | Work 카드/머무르기 | 승인 카드/누름 | 실패 이유 | 증거/연속성 |",
    "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |",
    ...summary.rows.map((row) => [
      row.index, row.conversation, row.newChat ? "새" : "이어", `${row.model ?? "기본"}/${row.effort ?? "기본"}`,
      row.status, (row.durationMs / 1000).toFixed(1), row.answerSource ?? "-", yes(row.agentMessage),
      row.threadStatuses.join(" → ") || "-",
      row.job ? `${row.job.delivery}/${row.job.phase}${row.job.resumes ? ` r${row.job.resumes}` : ""}` : "-",
      row.duplicateSends, row.disconnect ?? "-",
      `${yes(row.handoffSeen)}/${row.job?.stayClicked ? 1 : 0}`,
      `${row.job?.approvalCards ?? 0}/${row.job?.approvalClicks ?? 0}`,
      (row.error ?? "").replaceAll("|", "\\|"),
      `${yes(validRowEvidence(row))}/${yes(row.continuityVerified)}`,
    ].join(" | ")).map((line) => `| ${line} |`),
    "",
    "계정 경고, \"Work에서 계속하기\" 누름 (core 에 누르는 경로가 없다), 화면에서 본 것은 기록 양식에 손으로 적는다.",
    "",
  ];
  return lines.join("\n");
}

/** Gateway 의 한 host 에 붙는 JSON-RPC client 이다. Desktop 의 `gatewayConnection.ts` 와 같은 통로이다. */
export class HostClient {
  #socket;
  #next = 1;
  #pending = new Map();
  #listeners = new Set();
  closed;
  isClosed = false;
  rpcTimeoutMs;
  static async open(endpoint, host, rpcTimeoutMs) {
    const client = new HostClient();
    client.rpcTimeoutMs = rpcTimeoutMs;
    const socket = new WebSocket(`ws://localhost/host/${encodeURIComponent(host)}`, {
      createConnection: () => connect(endpoint), perMessageDeflate: false, maxPayload: 256 * 1024 * 1024,
      handshakeTimeout: rpcTimeoutMs,
    });
    client.#socket = socket;
    client.closed = new Promise(done => {
      socket.on("close", () => { client.#failAll("rpc_closed"); done(); });
      socket.on("error", () => { client.#failAll("rpc_closed"); done(); });
    });
    socket.on("message", data => client.#receive(String(data)));
    try {
      await new Promise((done, fail) => {
        const timer = setTimeout(() => { socket.terminate(); fail(new Error("rpc_timeout")); }, rpcTimeoutMs);
        socket.once("open", () => { clearTimeout(timer); done(); });
        socket.once("error", () => { clearTimeout(timer); fail(new Error("rpc_closed")); });
      });
      await client.request("initialize", { clientInfo: { name: "akra-g2-runner", version: "1" } });
      socket.send(JSON.stringify({ jsonrpc: "2.0", method: "initialized" }));
      return client;
    } catch (error) { client.close(); throw error; }
  }
  #failAll(code) {
    this.isClosed = true;
    for (const entry of [...this.#pending.values()]) entry.finish(new Error(code));
  }
  request(method, params, timeoutMs = this.rpcTimeoutMs) {
    if (this.isClosed || this.#socket.readyState !== WebSocket.OPEN) return Promise.reject(new Error("rpc_closed"));
    const id = this.#next++;
    return new Promise((resolveResult, reject) => {
      const finish = (error, result) => {
        if (!this.#pending.delete(id)) return;
        clearTimeout(timer);
        if (error) reject(error); else resolveResult(result);
      };
      const timer = setTimeout(() => finish(new Error("rpc_timeout")), Math.max(1, timeoutMs));
      this.#pending.set(id, { finish });
      try { this.#socket.send(JSON.stringify({ jsonrpc: "2.0", id, method, params }), error => {
        if (error) finish(new Error("rpc_closed"));
      }); } catch { finish(new Error("rpc_closed")); }
    });
  }
  listen(listener) { this.#listeners.add(listener); return () => this.#listeners.delete(listener); }
  close() { this.#failAll("rpc_closed"); this.#socket.terminate(); }
  #receive(text) {
    let message;
    try { message = JSON.parse(text); } catch { return; }
    const pending = message.id !== undefined && message.method === undefined && this.#pending.get(message.id);
    if (pending) {
      if (message.error) pending.finish(new Error(redact(message.error.message) ?? "unclassified_error"));
      else pending.finish(null, message.result);
      return;
    }
    if (message.method) for (const listener of this.#listeners) listener(message);
  }
}

/** 이 실행기가 띄운 Desktop 만 끄고 다시 띄운다. 사용자의 다른 프로세스는 건드리지 않는다. */
// 실행기가 띄우는 Desktop 의 환경이다. 실제 `~/.codex` 는 Gateway 의 기록 읽기(`AKRA_CHATS_CODEX_HOME`)만 쓴다.
// Desktop 과 그 아래 프로세스는 빈 CODEX_HOME 을 받고, 기록 읽기 토큰 경로는 받지 않는다.
export function desktopEnvironment(base, options, emptyCodexHome) {
  return {
    ...base, AKRA_GATEWAY_ENDPOINT: options.endpoint,
    // Desktop 이 쓰는 작업 기록과 이 실행기가 읽는 작업 기록이 같아야 한다.
    ...(options.tunnelHome && { AKRA_TUNNEL_HOME: options.tunnelHome }),
    // 이 Desktop 이 사용자의 Gateway 데몬을 띄우지 않게 한다.
    AKRA_GATEWAY_BIN: join(options.out, "no-gateway-daemon.exe"),
    CODEX_HOME: emptyCodexHome, AKRA_CHATS_CODEX_HOME: "",
  };
}

export class DesktopProcess {
  child;
  restarts = 0;
  constructor(command, env) { this.command = command; this.env = env; }
  get pid() { return this.child?.pid; }
  get alive() { return !!this.child?.pid && this.child.exitCode === null && this.child.signalCode === null; }
  async start() {
    if (this.alive) throw new Error("desktop_previous_still_running");
    const child = spawn(this.command[0], this.command.slice(1), { env: this.env, stdio: "ignore", windowsHide: true, detached: process.platform !== "win32" });
    this.child = child;
    await new Promise((done, fail) => {
      child.once("spawn", done);
      child.on("error", () => fail(new Error("desktop_spawn_failed")));
    });
    if (!this.alive) throw new Error("desktop_spawn_failed");
  }
  async stop() {
    const child = this.child;
    if (!this.alive) return;
    let onExit;
    const exited = new Promise(done => { onExit = () => done(true); child.once("exit", onExit); });
    try {
      if (process.platform === "win32") {
        const result = spawnSync(join(process.env.SystemRoot ?? "C:\\Windows", "System32", "taskkill.exe"), ["/PID", String(child.pid), "/T", "/F"], { windowsHide: true, timeout: 10_000 });
        if (result.error || result.status !== 0) throw new Error("desktop_stop_failed");
      } else process.kill(-child.pid, "SIGKILL");
      const confirmed = await Promise.race([exited, sleep(10_000).then(() => false)]);
      if (!confirmed || this.alive) throw new Error("desktop_stop_unconfirmed");
    } finally { child.off("exit", onExit); }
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
    if (message.method === "thread/status/changed") statuses.push(safeEnum(params.status?.type, THREAD_STATES) ?? "unknown");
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
    status: "notStarted", durationMs: 0, agentMessage: false, threadStatuses: statuses, duplicateSends: 0, startCount: 0, handoffSeen: false,
  };
  try {
    const response = await client.request("turn/start", {
      threadId, input: [{ type: "text", text: step.prompt, text_elements: [] }],
      ...(step.model && { model: step.model }), ...(step.effort && { effort: step.effort }),
    }, Math.min(turnTimeoutMs, options.rpcTimeoutMs));
    turnId = response?.turn?.id;
    if (typeof turnId !== "string" || !turnId) { turnId = undefined; throw new Error("turn/start returned no turn id"); }
    for (const message of early.splice(0)) handle(message);
    let restartedAt;
    let oldLease;
    let newPid;
    let timedOut = false;
    while (!completed) {
      const job = tunnelHome ? readJobRecord(tunnelHome, turnId) : null;
      if (job?.reason === "chat_work_handoff" || job?.stayClicked) row.handoffSeen = true;
      const elapsed = Date.now() - started;
      // 끊김: 보낸 것이 확인된 뒤 이 실행기의 Desktop 을 끄고 다시 띄운다. 시간만 보는 길은 tunnel home 이 없을 때뿐이다.
      if (recover && desktop && restartedAt === undefined && (SENT.has(job?.delivery) || (!tunnelHome && elapsed >= options.recoverAfterMs))) {
        oldLease = tunnelHome ? readLease(tunnelHome) : null;
        if (tunnelHome && (!oldLease || oldLease.pid !== desktop.pid || job.invalid || job.markerCount !== 1
            || job.sendAttempts !== 1 || job.observedGeneration !== oldLease.generation)) {
          // Do not stop before an exact observation of the one sent marker.
          oldLease = null;
        }
        if (tunnelHome && !oldLease) {
          if (elapsed >= turnTimeoutMs) row.deliveryUnknown = true;
        } else {
        if (tunnelHome) row.sentBeforeDisconnect = true;
        await desktop.stop();
        row.disconnect = completed ? "afterTurn" : "duringTurn";
        await sleep(options.downMs);
        await desktop.start();
        newPid = desktop.pid;
        desktop.restarts++;
        restartedAt = Date.now();
        }
      }
      if (!timedOut && elapsed >= turnTimeoutMs) {
        // 멈춘 턴은 중지만 요청한다. 다시 보내지 않는다.
        timedOut = true;
        await client.request("turn/interrupt", { threadId, turnId }, Math.min(options.rpcTimeoutMs, 120_000)).catch(() => {
          row.deliveryUnknown = true;
        });
      }
      if (timedOut && elapsed >= turnTimeoutMs + 120_000) { row.deliveryUnknown = true; break; }
      await Promise.race([sleep(1_000), client.closed]);
      if (client.isClosed && !completed) throw new Error("Gateway connection closed during the turn");
    }
    if (recover && desktop && restartedAt === undefined) {
      // 턴이 끊김 전에 끝났다. 재시작 경로는 그래도 돌리되 회수로 세지 않는다.
      await desktop.stop();
      await sleep(options.downMs);
      await desktop.start();
      desktop.restarts++;
      row.disconnect = "afterTurn";
    }
    await sleep(500); // 턴 끝의 thread/status/changed 를 받는다.
    row.status = safeEnum(completed?.status, new Set(["completed", "failed", "interrupted"])) ?? "noCompletion";
    row.durationMs = count(completed?.durationMs) ?? Date.now() - started;
    if (!completed) row.deliveryUnknown = true;
    row.error = redact(completed?.error?.message ?? (completed ? undefined : "no turn/completed within the timeout"));
    row.agentMessage = !!agent;
    row.answerSource = safeEnum(agent?.akraAnswerSource, SOURCES);
    row.answerLength = typeof agent?.text === "string" ? agent.text.length : undefined;
    row.answerSha256 = typeof agent?.text === "string" && agent.text ? sha256(agent.text).slice(0, 12) : undefined;
    if (agent?.akraRecordError) row.recordError = redact(agent.akraRecordError);
    row.success = row.status === "completed" && typeof agent?.text === "string" && !!agent.text.trim();
    row.timedOut = timedOut;
    // 한 턴에 driver 요청 id 는 하나이다: turn/started 가 2번 이상이거나, 턴 동안 다른 id 의 작업 기록이 생기면 중복이다.
    row.startCount = starts;
    row.duplicateSends = Math.max(0, starts - 1);
    if (tunnelHome) {
      const own = sha256(turnId) + ".json";
      const added = [...jobFiles(tunnelHome)].filter((name) => !options.jobsBefore.has(name) && name !== own);
      for (const name of added) options.counted.add(name);
      row.duplicateSends += added.length;
      row.job = readJobRecord(tunnelHome, turnId);
      if (row.job?.reason === "chat_work_handoff" || row.job?.stayClicked) row.handoffSeen = true;
      if (row.disconnect === "duringTurn") {
        const lease = readLease(tunnelHome);
        row.observedAfterRestart = !!oldLease && !!lease && lease.pid === newPid
          && lease.generation > oldLease.generation && row.job?.observedGeneration === lease.generation
          && row.job?.observationCount > 0 && desktop.alive;
      }
    }
    row.stallWithoutCard = timedOut && !row.handoffSeen && !(row.job?.approvalCards > 0);
  } catch (error) {
    row.status = "deliveryUnknown";
    row.deliveryUnknown = true;
    row.success = false;
    row.error = redact(String(error?.message ?? error));
    row.durationMs = Date.now() - started;
    row.startCount = starts;
    if (tunnelHome && turnId) row.job = readJobRecord(tunnelHome, turnId);
  } finally {
    unlisten();
  }
  return { row, turnId };
}

const LIMIT = /rate_limited|usage_limit|retry after/i;

export async function runG2(options) {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(options.approvedOn ?? "")) throw new Error("invalid_approval_date");
  const plan = turnPlan(options.turns, options.perThread);
  const rpcTimeoutMs = options.rpcTimeoutMs ?? 30_000;
  // Validate local paths before issuing any RPC or starting a process.
  options = { ...options, rpcTimeoutMs, out: prepareOutputDirectory(options.out),
    tunnelHome: options.tunnelHome ? allowedTunnelHome(options.tunnelHome) : undefined };
  const client = await HostClient.open(options.endpoint, POC_HOST, rpcTimeoutMs);
  try {
    const models = new Set(((await client.request("model/list", {}))?.data ?? []).map(model => model.id));
    for (const step of plan) {
      if (step.model && !models.has(step.model)) throw new Error("model_unavailable");
    }
  } catch (error) { client.close(); throw error; }
  const before = options.tunnelHome ? jobFiles(options.tunnelHome) : new Set();
  let desktop;
  if (options.desktopCommand) {
    const emptyCodexHome = contained(options.out, "empty-codex-home");
    mkdirSync(emptyCodexHome, { mode: 0o700 });
    desktop = new DesktopProcess(options.desktopCommand, desktopEnvironment(process.env, options, emptyCodexHome));
  }
  const rows = [];
  const turnIds = [];
  const counted = new Set();
  let stopped;
  let interrupted = false;
  const usedKeys = new Set();
  const seenTurnIds = new Set(), seenMarkers = new Set();
  let previousKey;
  const onSignal = () => { interrupted = true; };
  process.once("SIGINT", onSignal);
  try {
    if (desktop) {
      await desktop.start();
      await sleep(options.desktopWarmupMs);
      if (!desktop.alive) throw new Error("desktop_spawn_failed");
    }
    let threadId;
    let failures = 0;
    for (const step of plan) {
      if (interrupted) { stopped = "interrupted by the operator"; break; }
      if (client.isClosed) { stopped = "Gateway connection closed"; break; }
      if (step.newChat) {
        previousKey = undefined;
        // 새 대화를 열지 못하면 멈춘다. 그때까지의 결과는 아래에서 쓴다.
        threadId = await client.request("thread/start", {}).then((result) => result?.thread?.id, (error) => {
          stopped = `thread/start failed: ${redact(String(error?.message ?? error))}`;
        });
        if (typeof threadId !== "string" || !threadId) { stopped ??= "thread/start returned no thread id"; break; }
      }
      const recover = step.index === options.recoverTurn;
      const jobsBefore = options.tunnelHome ? jobFiles(options.tunnelHome) : new Set();
      const { row, turnId } = await runTurn(client, threadId, step, { ...options, desktop, recover, jobsBefore, counted });
      row.identityVerified = !!turnId && !!row.job?.markerKey && !seenTurnIds.has(turnId)
        && !seenMarkers.has(row.job.markerKey) && !before.has(sha256(turnId) + ".json");
      if (turnId) seenTurnIds.add(turnId);
      if (row.job?.markerKey) seenMarkers.add(row.job.markerKey);
      row.continuityVerified = continuity(row, previousKey, usedKeys);
      if (step.newChat && row.continuityVerified) {
        previousKey = row.job.conversationKey;
        usedKeys.add(previousKey);
      }
      rows.push(row);
      if (turnId) turnIds.push(turnId);
      if (row.deliveryUnknown) { stopped = "delivery_unknown"; break; }
      if (!options.smoke && row.success && !row.continuityVerified) { stopped = "conversation_or_send_evidence_unknown"; break; }
      console.log(`turn ${row.index}/${plan.length}: ${row.status} ${(row.durationMs / 1000).toFixed(1)}s${row.error ? ` (${row.error})` : ""}`);
      failures = row.success && row.continuityVerified ? 0 : failures + 1;
      if (LIMIT.test(row.error ?? "")) { stopped = "usage limit"; break; }
      if (options.maxConsecutiveFailures > 0 && failures >= options.maxConsecutiveFailures) { stopped = `${failures} failures in a row`; break; }
      // 다시 띄운 Desktop 이 local 연결과 페이지를 다시 준비할 시간을 준다.
      await sleep(recover ? Math.max(options.gapMs, options.desktopWarmupMs) : options.gapMs);
    }
  } catch (error) {
    stopped ??= redact(String(error?.message ?? error));
  } finally {
    process.off("SIGINT", onSignal);
    try { await desktop?.stop(); } catch { stopped = "desktop_stop_unconfirmed"; }
    client.close();
  }
  // 턴 사이에 생긴 작업 기록 가운데 이 실행기의 턴이 아닌 것은 다른 id 로 보낸 송신일 수 있다.
  let unattributedJobRecords = 0;
  if (options.tunnelHome) {
    const expected = new Set(turnIds.map((id) => sha256(id) + ".json"));
    try {
      unattributedJobRecords = [...jobFiles(options.tunnelHome)]
        .filter((name) => !before.has(name) && !expected.has(name) && !counted.has(name)).length;
    } catch { stopped = "job_evidence_unreadable"; }
  }
  const summary = summarize(rows, {
    date: new Date().toLocaleDateString("sv-SE"), approvedOn: options.approvedOn, plannedTurns: options.turns,
    perThread: options.perThread, recoverTurn: options.recoverTurn, desktopRestarts: desktop?.restarts ?? 0,
    smoke: options.smoke === true, duplicateEvidence: options.tunnelHome ? "jobRecords" : "gatewayOnly", unattributedJobRecords, ...(stopped && { stopped }),
  });
  const out = verifiedDir(options.out);
  // Do not follow links or overwrite an operator's previous results.
  writeFileSync(contained(out, "g2-result.json"), JSON.stringify(summary, null, 2) + "\n", { flag: "wx", mode: 0o600 });
  writeFileSync(contained(out, "g2-result.md"), renderMarkdown(summary), { flag: "wx", mode: 0o600 });
  return summary;
}

const USAGE = `usage: node scripts/chatgpt-g2-runner.mjs --endpoint <pipe|socket> --approved-on <YYYY-MM-DD> --out <dir>
  [--smoke] [--turns 20] [--per-thread 5] [--tunnel-home <dir>] [--desktop electron|stub]
  [--recover-turn 3] [--recover-after-ms 20000] [--turn-timeout-ms 900000] [--gap-ms 5000]
  [--max-consecutive-failures 3] [--desktop-warmup-ms 30000]
env: AKRA_GATEWAY_ENDPOINT (endpoint), AKRA_TUNNEL_HOME (tunnel home)`;

export function parseOptions(argv, env = process.env) {
  const { values } = parseArgs({ args: argv, options: { smoke: { type: "boolean" }, ...Object.fromEntries([
    "endpoint", "approved-on", "out", "turns", "per-thread", "tunnel-home", "desktop", "recover-turn", "recover-after-ms",
    "turn-timeout-ms", "gap-ms", "max-consecutive-failures", "desktop-warmup-ms", "rpc-timeout-ms",
  ].map((name) => [name, { type: "string" }])) } });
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
  } else if (values.desktop === "stub" && values.smoke) {
    desktopCommand = [process.execPath, "-e", "setInterval(() => {}, 1000)"];
  } else if (values.desktop) {
    throw new Error("--desktop must be electron (or stub for smoke only)");
  }
  const turns = number("turns", 20);
  const perThread = number("per-thread", 5);
  if (turns < 1 || turns > 20 || perThread < 1 || perThread > turns) throw new Error("invalid_turn_plan");
  if (!values.smoke && (turns !== 20 || perThread !== 5)) throw new Error("formal G2 requires 20 turns / 5 per thread; use --smoke");
  const tunnelHome = values["tunnel-home"] || env.AKRA_TUNNEL_HOME || undefined;
  if (!values.smoke && (!tunnelHome || values.desktop !== "electron")) throw new Error("formal G2 requires tunnel home and owned Electron Desktop");
  const recoverTurn = desktopCommand ? number("recover-turn", 3) : 0;
  if (!values.smoke && (recoverTurn < 1 || recoverTurn > turns)) throw new Error("invalid_recovery_turn");
  const rpcTimeoutMs = number("rpc-timeout-ms", 30_000);
  const turnTimeoutMs = number("turn-timeout-ms", 900_000);
  if (!rpcTimeoutMs || !turnTimeoutMs || rpcTimeoutMs > 120_000) throw new Error("invalid_timeout");
  return {
    endpoint, approvedOn: values["approved-on"], out: isAbsolute(values.out) ? resolve(values.out) : resolve(tmpdir(), values.out), turns, perThread,
    tunnelHome: tunnelHome ? resolve(tunnelHome) : undefined, desktopCommand, smoke: values.smoke === true, rpcTimeoutMs,
    recoverTurn, recoverAfterMs: number("recover-after-ms", 20_000),
    turnTimeoutMs, gapMs: number("gap-ms", 5_000),
    maxConsecutiveFailures: number("max-consecutive-failures", 3), desktopWarmupMs: number("desktop-warmup-ms", 30_000),
    downMs: 3_000,
  };
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try {
    const summary = await runG2(parseOptions(process.argv.slice(2)));
    console.log(`G2 ${summary.gateStatus === "smoke" ? "SMOKE" : summary.pass ? "AUTOMATED_PASS (manual review required)" : "FAIL"}: ${JSON.stringify(Object.fromEntries(Object.entries(summary.criteria).map(([name, { value }]) => [name, value])))}`);
    process.exit(summary.gateStatus === "smoke" || summary.pass ? 0 : 1);
  } catch (error) {
    console.error(redact(String(error?.message ?? error)));
    process.exit(2);
  }
}
