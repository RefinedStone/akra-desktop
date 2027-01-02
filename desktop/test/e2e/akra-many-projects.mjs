// 실제 창·Gateway·SQLite·Git과 가짜 외부 포트를 연결한다 (#4648). 앱에 결과를 주입하지 않는다.
// cargo build --locked --bin akra-gateway와 cargo test --locked --lib --no-run의 실행 파일을 쓴다.
import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { setTimeout as wait } from "node:timers/promises";
import { _electron as electron } from "playwright-core";
import { closeApp } from "./fixtures/closeApp.mjs";
import { createWorld } from "./fixtures/contextWorld.mjs";
import { drawAlways, observeHiddenWindow } from "./fixtures/hiddenWindow.mjs";

const desktop = resolve(import.meta.dirname, "../..");
const output = process.env.AKRA_E2E_ARTIFACT_DIR ?? join(desktop, "test-results/akra-many-projects");
const workGateway = process.env.AKRA_WORK_GATEWAY_BIN;
assert.ok(workGateway, "Set AKRA_WORK_GATEWAY_BIN to the akra_ade test executable.");
mkdirSync(output, { recursive: true });
const scenarios = [];
const read = (file) => JSON.parse(readFileSync(file, "utf8"));
const peak = { model: 0, kernel: 0, dot: 0 };
const local = (repo, text) => repo.name + "에 " + text;
const definitions = [
  ["솔방울", "pine", "환불 표시를 넣어 줘."],
  ["은하수", "galaxy", "예약 시간을 고쳐 줘."],
  ["노을빛", "sunset", "배송지를 추가해 줘."],
];
const passed = (what) => { scenarios.push(what); console.log("PASS " + what); };
const path = "index.js";
const autoWatch = label => ["auto", "moving", "atomic-race", "atomic-unsupported", "atomic-lost"].includes(label);
const watchScenario = label => label === "watch" || autoWatch(label);
const note = "어디에 표시할까요?";
const refund = "환불 표시 색상은 다홍 한 가지로 정했습니다.";

function seed(world, borrowed, guard = false, progress = false) {
  const repos = definitions.map(([name, slug, ask], index) => {
    const repo = { name, slug, ask, remote: "sample/" + slug, id: "R_" + slug, branch: "dev-" + slug, index };
    if (guard && !index) repo.branch = "dev";
    if (progress && !index) repo.branch = "main";
    repo.goal = local(repo, ask);
    repo.code = "export const color = '" + slug + "';\n";
    repo.folder = world.repository(name, repo.remote, repo);
    if (guard && !index) {
      writeFileSync(join(repo.folder, "preferences.json"), JSON.stringify({ rememberModel: true, theme: "system" }) + "\n");
      world.git(repo.folder, "add", "preferences.json");
      world.git(repo.folder, "commit", "-qm", "baseline");
    }
    repo.base = world.git(repo.folder, "rev-parse", "HEAD");
    const lines = borrowed && index === 2 ? ["환불 표시 색상은?", refund] : [name + " 색상은?", name + "의 색상은 그대로 둡니다."];
    world.talk(repo.folder, lines, 2 + index);
    return repo;
  });
  assert.equal(world.migrate(), 3);
  assert.equal(new Set(repos.map(r => r.base)).size, 3);
  return repos;
}

function projectOf(repos, repository) {
  const repo = repos.find(r => r.id === repository.id);
  assert.ok(repo, "known GitHub id");
  assert.deepEqual(repository, { id: repo.id, workspace: repo.folder, baseBranch: repo.branch });
  return repo;
}

// 대역도 실제 Git의 내용, 브랜치와 커밋으로만 답한다. 같은 저장소에서만 검토하고 합친다.
function openPull(s, repo, attempt, baseSha) {
  const git = (...args) => s.world.git(repo.folder, ...args);
  const repair = attempt === "repair";
  if (!repair) assert.equal(baseSha, repo.base);
  assert.equal(git("rev-parse", "HEAD"), baseSha);
  assert.equal(git("branch", "--show-current"), repo.branch);
  assert.equal(git("remote", "get-url", "origin"), "https://github.com/" + repo.remote + ".git");
  const number = s.pulls.length + 31;
  const headBranch = "work/" + repo.slug + "-" + number;
  git("switch", "--quiet", "-c", headBranch, baseSha);
  const changed = repair ? "preferences.json" : path;
  if (repair) writeFileSync(join(repo.folder, changed), JSON.stringify({rememberModel:true, theme:"dark"}) + "\n");
  else writeFileSync(join(repo.folder, changed), "export const ready = " + number + ";\n", { flag: "a" });
  git("add", changed);
  git("commit", "--quiet", "-m", "fixture " + attempt);
  const headSha = git("rev-parse", "HEAD");
  const diff = git("diff", "--no-color", baseSha, headSha, "--", changed);
  const patch = diff.slice(diff.indexOf("@@"));
  git("switch", "--quiet", repo.branch);
  const pull = { repositoryId: repo.id, number, url: "https://github.com/" + repo.remote + "/pull/" + number,
    headBranch, baseBranch: repo.branch, baseSha, headSha, openedAt: new Date().toISOString(),
    path: changed, patch, passed: true, body: "fixture " + attempt, mergeSha: null };
  s.pulls.push(pull);
  return pull;
}

function github(s, name, { repository, query }) {
  const repo = projectOf(s.repos, repository);
  if (name === "github.remoteHead") {
    assert.equal(repo.branch, "dev");
    const git = (...args) => s.world.git(repo.folder, ...args);
    assert.equal(git("remote", "get-url", "origin"), "https://github.com/" + repo.remote + ".git");
    return git("rev-parse", "refs/heads/dev");
  }
  assert.equal(query.name, repo.remote);
  const same = s.pulls.filter(p => p.repositoryId === repo.id);
  if (name === "github.list") return same.toReversed();
  const p = same.find(item => item.number === query.number);
  assert.ok(p, "pull belongs to this repository");
  if (name === "github.read") return p;
  if (name === "github.mergeExactRepair") {
    assert.equal(p.body, "fixture repair");
    assert.equal(repo.branch, "dev");
    assert.equal(query.method, "Rebase");
    const git = (...args) => s.world.git(repo.folder, ...args);
    assert.equal(git("remote", "get-url", "origin"), "https://github.com/" + repo.remote + ".git");
    // Deliberately change the independent fixture remote tip *after* all
    // service preflight checks, at the provider effect boundary. The old
    // local origin/dev ref is untouched.
    if (s.label === "atomic-race") git("commit", "--allow-empty", "-qm", "concurrent provider change");
    if (s.label === "atomic-unsupported") return "unsupported";
    // This fixture owns the serialized PR record and compares pinned repo,
    // PR/head, branch and its actual Git ref, not the earlier GET response.
    if (p.mergeSha !== null || query.head !== p.headSha || query.baseBranch !== p.baseBranch ||
        query.base?.[0] !== repo.id || query.base?.[1] !== p.baseSha ||
        git("rev-parse", "refs/heads/" + p.headBranch) !== query.head ||
        git("rev-parse", "refs/heads/dev") !== query.base[1]) return "blocked";
    assert.deepEqual(git("rev-list", "--parents", "-n", "1", query.head).split(" "),
      [query.head, query.base[1]], "synthetic repair has exactly one direct base parent");
    assert.equal(git("branch", "--show-current"), "dev");
    // Git's expected-old-value CAS applies to the actual isolated branch
    // ref. Detach first so switching back updates the working tree.
    git("switch", "--quiet", "--detach");
    try {
      git("update-ref", "refs/heads/dev", query.head, query.base[1]);
    } finally {
      git("switch", "--quiet", "dev");
    }
    p.mergeSha = git("rev-parse", "HEAD");
    assert.equal(p.mergeSha, p.headSha);
    s.merged.push({ id: repo.id, number: p.number });
    return p.mergeSha;
  }
  assert.equal(name, "github.merge");
  assert.notEqual(p.body, "fixture repair", "JSON repairs may never use generic merge");
  assert.equal(p.mergeSha, null, "merge only once");
  assert.equal(query.head, p.headSha);
  assert.equal(query.baseBranch, p.baseBranch);
  const git = (...args) => s.world.git(repo.folder, ...args);
  assert.equal(git("branch", "--show-current"), repo.branch);
  assert.equal(git("rev-parse", "HEAD"), p.baseSha);
  if (query.base) assert.deepEqual(query.base, [repo.id, p.baseSha]);
  git("merge", "--ff-only", p.headSha);
  p.mergeSha = git("rev-parse", "HEAD");
  assert.equal(p.mergeSha, p.headSha);
  s.merged.push({ id: repo.id, number: p.number });
  return p.mergeSha;
}

function route(s, data) {
  const turns = data.messages.map(({ number, text, occurrence }) => {
    const target = s.repos.find(r => text.includes(r.name));
    const action = target ? "plan" : "ask";
    return { number, text, occurrence, action, project: target?.key ?? "", workId: "", reply: "확인하겠습니다.",
      answers: [], cites: [], appliesTo: [], keep: "" };
  });
  for (const turn of turns) {
    if (turn.project) assert.ok(data.projects.some(p => p.id === turn.project), "candidate supplied");
  }
  return { turns, search: [] };
}

function model(s, request) {
  const raw = JSON.parse(request.data);
  const data = raw.untrustedData ?? raw;
  if (raw.messages && !Array.isArray(raw.projects)) {
    return { turns: [{ heard: raw.messages.map(m => m.number), action: "talk", workId: "", reply: "지금은 모릅니다.",
      answers: [], cites: [], ...(raw.records && { project: "", keep: [] }) }] };
  }
  if (raw.messages) {
    assert.ok([...request.data].length + [...request.instructions].length <= 6000);
    return route(s, data);
  }
  if (data.dotText) return { result: "done", line: "새 사실이 없습니다.", artifact: { findings: [] } };
  if (data.said !== undefined) return { result: "done", line: "확인했습니다.", artifact: { decisions: [] } };
  if (data.files) return { result: "done", line: "파일을 골랐습니다.", artifact: { paths: [path] } };
  if (data.code !== undefined) {
    return { result: "ready", line: "한 단계로 나누었습니다.", artifact: { chunks: [
      { title: "표시 바꾸기", task: data.goal, needs: [], after: [], keeps: data.owed, expectedLines: 12, model: "", effort: "" },
    ], unneeded: [] } };
  }
  if (data.facts && data.decisions) {
    const decision = { ask: "표시 위치", personAsk: note, answer: "", by: "person",
      source: "", check: "", options: ["위쪽", "아래쪽"] };
    const plan = { check: "화면에서 확인합니다.", sheet: [], decisions: [decision] };
    const coverage = data.pastQuestions?.map(({ number, ask, answers }) => {
      const [{ piece }] = answers;
      assert.equal(piece.text, refund);
      plan.decisions.push({ ask, personAsk: "어떤 색을 쓸까요?", answer: piece.text, by: "past",
        source: piece.sourceRef, check: "환불 표시의 색상을 확인합니다.", options: [] });
      return { number, decision: ask, why: "", pieceId: piece.pieceId, projectId: piece.projectId };
    });
    return { result: "person", line: "위치를 골라 주세요.", artifact: coverage ? { plan, coverage } : plan };
  }
  assert.match(request.data, autoWatch(s.label) ? /export const ready|rememberModel/ : /export const ready/);
  return { result: "pass", line: "검토를 통과했습니다.", artifact: { findings: [] } };
}

function count(s, kind, n) {
  s.active[kind] += n;
  peak[kind] = Math.max(peak[kind], s.active[kind]);
  assert.ok(s.active[kind] >= 0 && s.active[kind] <= { model: 3, kernel: 2, dot: 3 }[kind], kind + " capacity");
}

function kernel(s, method, input) {
  const repo = projectOf(s.repos, input.repository);
  const id = input.attempt;
  if (method === "kernel.handOver") {
    assert.ok(!s.jobs.has(id), "same kernel attempt was sent twice");
    // 시작 커밋이 없을 때만 그 저장소 통합 브랜치의 끝을 쓴다. 넘겨받은 시점의 값을 고정한다.
    const start = input.start === null ? s.world.git(repo.folder, "rev-parse", "refs/heads/" + repo.branch) : input.start;
    assert.equal(start, repo.base, "kernel must start at the approved commit of its own repository");
    count(s, "kernel", 1);
    s.jobs.set(id, { repo, input, start });
    return true;
  }
  assert.equal(method, "kernel.look");
  const job = s.jobs.get(id);
  if (!job) return "unknown";
  assert.equal(job.repo.id, repo.id);
  if (s.running.has(repo.id)) return "running";
  if (!job.pull) {
    job.pull = openPull(s, repo, id, job.start);
    count(s, "kernel", -1);
  }
  const { repositoryId, number, headSha } = job.pull;
  return { repositoryId, number, headSha };
}

function dot(s, method, input) {
  if (method === "dot.list") return "room-1";
  assert.equal(input.room, "room-1");
  if (method === "dot.watch") return true;
  if (method === "dot.messages") return [...s.messages];
  if (method === "dot.after") {
    const at = s.messages.findIndex(m => m.id === input.after);
    assert.notEqual(at, -1);
    return s.messages.slice(at + 1);
  }
  assert.equal(method, "dot.send");
  assert.equal(input.account, "sample-account-digest");
  assert.ok(input.requestId && !s.messages.some(m => m.requestId === input.requestId));
  count(s, "dot", 1);
  const message = { id: "msg-" + (s.messages.length + 1), requestId: input.requestId,
    createdAt: new Date().toISOString(), text: input.text, fromDot: false };
  s.messages.push(message);
  return message;
}

function effect(s, method, input) {
  if (method === "model") return model(s, input);
  if (method.startsWith("dot.")) return dot(s, method, input);
  if (method.startsWith("kernel.")) return kernel(s, method, input);
  if (method.startsWith("github.")) return github(s, method, input);
  assert.fail("unexpected port " + method);
}

// 요청 파일은 게시된 뒤에만 읽고 각 응답은 임시 파일에서 원자적으로 바꾼다.
// 실행을 끊어도 외부의 변경과 응답이 없었던 요청은 남긴다.
function observe(s) {
  const seen = new Set();
  const file = (name) => s.world.at("effects", name);
  function poll() {
    for (const name of readdirSync(file(""))) {
      if (!name.endsWith(".request") || seen.has(name)) continue;
      seen.add(name);
      const id = name.slice(0, -8);
      const { method, input } = read(file(name));
      const row = { method, input, id, at: Date.now() };
      s.events.push(row);
      if (method === "model") count(s, "model", 1);
      const respond = (result) => {
        assert.equal(row.reply, undefined, "one reply per call");
        const response = { id, result };
        writeFileSync(file(id + ".part"), JSON.stringify(response));
        renameSync(file(id + ".part"), file(id + ".response"));
        row.result = structuredClone(result);
        row.reply = Date.now();
        if (method === "model") count(s, "model", -1);
      };
      if (!s.before?.(row, respond)) {
        const result = effect(s, method, input);
        if (s.after?.(row, result)) row.lost = structuredClone(result);
        else respond(result);
      }
    }
  }
  const timer = setInterval(() => {
    if (!s.error) {
      try { poll(); } catch (e) { s.error = e; }
    }
  }, 10);
  return () => clearInterval(timer);
}

async function until(s, check, message, timeout = 45_000) {
  for (let end = performance.now() + timeout; ; ) {
    if (s.error) throw s.error;
    if (s.world.log().includes("panicked at")) throw new Error("Gateway panicked");
    const result = await check();
    if (result) return result;
    assert.ok(performance.now() < end, message);
    await wait(timeout > 60_000 ? 800 : 70);
  }
}

async function boot(s, { many, cycle }) {
  const { world } = s;
  const dir = world.at("akra", "akra-work");
  // Windows에서 Node가 먼저 만든 폴더는 상위 ACL을 물려받아 장부가 거절한다.
  // 스위치를 쓰기 전에 제품이 직접 비공개 폴더와 장부를 만들게 한다.
  if ((many || cycle) && !existsSync(dir)) {
    await world.start();
    await world.stop();
    assert.ok(existsSync(dir), "the Gateway must create its own private work directory");
  }
  for (const [name, enabled] of [["many-projects-enabled", many], ["cycle-enabled", cycle]]) {
    if (enabled) writeFileSync(join(dir, name), "");
    else rmSync(join(dir, name), { force: true });
  }
  await world.start();
  s.client = await world.second();
  s.get = () => s.client.ask("akra/work/read", { after: 0 });
  return s.get();
}

async function halt(s, signal) {
  s.client?.close();
  s.client = undefined;
  await s.world.stop(signal);
}

async function connect(s) {
  const home = s.world.at("home", "desktop-" + s.windows.length);
  mkdirSync(home, { recursive: true, mode: 0o700 });
  const env = { ...s.world.env, AKRA_DESKTOP_USER_DATA: home, AKRA_GATEWAY_ENDPOINT: s.world.endpoint,
    AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_LANGUAGE: "ko" };
  const app = await electron.launch({ executablePath: createRequire(import.meta.url)("electron"), args: [desktop], env });
  const info = { app };
  s.windows.push(info);
  const page = await app.firstWindow();
  page.setDefaultTimeout(15_000);
  page.on("pageerror", error => { s.error = error; });
  const hidden = await observeHiddenWindow(app, page);
  await drawAlways(app);
  await hidden.window.evaluate(win => win.setSize(1280, 860));
  Object.assign(info, { hidden, page });
  const at = id => page.getByTestId(id);
  await at("akra-open").click({ timeout: 60_000 });
  await at("akra-input").waitFor();
  return { page, at, hidden };
}

async function windowsOff(s) {
  while (s.windows.length) {
    const { hidden, app } = s.windows.pop();
    try { await hidden?.assertHidden(s.label); } finally { await closeApp(app); }
  }
}

async function send(ui, text) {
  await ui.at("akra-input").fill(text);
  await ui.at("akra-send").click();
}

async function configure(s) {
  const off = await boot(s, { many: true, cycle: true });
  assert.equal(off.projects, undefined);
  const status = await s.client.ask("akra/project/configure", { enabled: true, lockedProjects: [] });
  assert.equal(status.enabled, true);
  const list = await until(s, async () => {
    const result = await s.client.ask("akra/project/list");
    return result.projects.length === s.repos.length && result.projects;
  }, "three synthetic conversations");
  for (const r of s.repos) {
    const { project } = list.find(item => item.project.name === r.name);
    r.key = project.id;
    r.generation = project.generation;
  }
  assert.equal((await s.get()).projects, undefined, "the switch is read on startup");
  await halt(s);
}


// 대역이 실제로 받은 봉투를 검사한다. 듣기는 원문 전체, 각 일은 자기 조각만,
// 빌린 답은 해당 기획의 pastQuestions와 그 출처만 허용한다.
function auditModel(s, input) {
  const { untrustedData: data, messages, projects } = JSON.parse(input.data);
  if (messages) {
    if (projects) {
      assert.ok(s.spoken.includes(messages.map(m => m.text).join(" ")));
      assert.ok([...input.data + input.instructions].length <= 6000);
    }
    return;
  }
  if (data.dotText !== undefined) {
    assert.ok(s.messages.some(m => m.fromDot && m.text === data.dotText));
    noPrivateData(input, s.repos);
    return;
  }
  const { pastQuestions, ...plain } = data;
  const repo = s.repos.find(r => r.goal === data.goal);
  assert.ok(repo || s.unassigned?.includes(data.goal), "only the assigned clause is a goal");
  const envelope = { ...input, data: plain };
  noPrivateData(envelope, s.repos.filter(r => r !== repo));
  assert.ok(!JSON.stringify(envelope).includes(refund));
  if (pastQuestions) {
    assert.equal(s.label, "borrow");
    assert.equal(data.goal, s.unassigned[0]);
    assert.equal(pastQuestions.length, 1);
    assert.equal(pastQuestions[0].answers.length, 1);
    assert.equal(pastQuestions[0].answers[0].piece.text, refund);
    noPrivateData(pastQuestions, s.repos.slice(0, 2));
  }
  if (data.diff) {
    const pull = s.pulls.find(p => p.repositoryId === repo.id);
    assert.ok(data.diff.includes(repo.code.trim()));
    assert.ok(data.diff.includes("export const ready = " + pull.number));
    if (data.pull) {
      assert.equal(data.task, repo.goal);
      assert.deepEqual(data.pull, { headSha: pull.headSha, number: pull.number, repositoryId: repo.id });
    } else assert.equal(data.sha, pull.mergeSha);
  }
  if (repo && s.label === "three" && data.decisions?.length) {
    assert.deepEqual(data.decisions.map(d => d.answer), [repo.answer]);
    assert.ok(data.decisions[0].id.startsWith("plan-1-" + (repo.index + 1) + "-1/"));
  }
}

function audit(s) {
  if (watchScenario(s.label)) {
    assert.equal(s.merged.length, ["watch", "atomic-race", "atomic-unsupported"].includes(s.label) ? 1 : 2);
    // Audited after the hidden UI and Gateway have been stopped, not just
    // immediately after reboot when a duplicate reservation may still race.
    assert.equal(s.events.filter(e => e.method === "github.mergeExactRepair").length, s.label === "watch" ? 0 : 1);
    assert.equal(s.events.filter(e => e.method === "github.merge" && e.input.query.number !== 31).length, 0);
    assert.equal(s.messages.filter(m => !m.fromDot).length, 2);
    assert.equal(s.jobs.size, 0);
    return [];
  }
  if (s.label === "progress" || s.label === "cold") {
    assert.deepEqual(s.events.filter(e => ["model", "dot.send", "kernel.handOver"].includes(e.method)), []);
    assert.equal(s.spoken.length, 30 + 3 + (s.label === "progress" ? 3 : 0));
    return [];
  }
  const router = s.events.filter(e => e.method === "model" && JSON.parse(e.input.data).projects);
  if (s.label !== "switches") {
    assert.equal(s.spoken.length, 1);
    assert.ok(router.length > 0 && router.length <= 4);
  }
  for (const { method, input } of s.events) {
    if (method === "model") auditModel(s, input);
    if (method === "dot.send") {
      const [repo, ...other] = s.repos;
      noPrivateData(input, other);
      for (const text of [repo.remote, repo.branch, repo.goal]) assert.ok(input.text.includes(text));
    }
    if (method === "kernel.handOver") {
      const repo = projectOf(s.repos, input.repository);
      const goal = s.label === "stopped" && repo.index === 0 ? s.unassigned[0] : repo.goal;
      const answer = s.label === "three" ? repo.answer : "위쪽";
      assert.equal(input.task, goal + "\n\n지킬 결정:\n- " + note + ": " + answer);
      assert.equal(input.title, "표시 바꾸기");
      noPrivateData(input, s.repos.filter(r => r !== repo));
    }
  }
  const lookupFile = s.world.at("home", "lookups.jsonl");
  const lookups = existsSync(lookupFile) ? readFileSync(lookupFile, "utf8").trim().split("\n").map(JSON.parse) : [];
  for (const { args, result } of lookups) {
    const repo = s.repos.find(r => "repos/" + r.remote === args[2]);
    assert.deepEqual(result, { node_id: repo.id, full_name: repo.remote, default_branch: repo.branch });
  }
  for (const r of s.repos) {
    const pull = s.pulls.find(p => p.repositoryId === r.id);
    const git = (...args) => s.world.git(r.folder, ...args);
    assert.equal(git("branch", "--show-current"), r.branch);
    assert.equal(git("rev-parse", "HEAD"), pull?.mergeSha ?? r.base);
    assert.equal(git("status", "--porcelain"), "");
    if (pull?.mergeSha) {
      assert.equal(git("show", "HEAD:" + path).replaceAll("\r\n", "\n"),
        r.code + "export const ready = " + pull.number + ";");
      assert.ok(lookups.some(l => l.result.node_id === r.id));
    }
  }
  if (s.label === "three") {
    assert.equal(s.active.kernel, 0);
    assert.deepEqual(s.merged.map(m => m.id).sort(), s.repos.map(r => r.id).sort());
    assert.equal(s.events.filter(e => e.method === "kernel.handOver").length, 3);
    assert.equal(s.events.filter(e => e.method === "github.merge").length, 3);
    assert.equal(s.events.filter(e => e.method === "model" && JSON.parse(e.input.data).untrustedData?.diff).length, 6);
  }
  return lookups;
}

async function scenario(label, test) {
  if (process.argv.length > 2 && !process.argv.slice(2).includes(label)) return;
  const s = { label, events: [], spoken: [], windows: [], jobs: new Map(), pulls: [], merged: [], running: new Set(),
    active: { model: 0, kernel: 0, dot: 0 }, messages: [] };
  const world = createWorld({ gateway: process.env.AKRA_GATEWAY_BIN, codex: process.env.AKRA_CODEX_ENTRY, workGateway,
    inspect: (from, data, ...args) => {
      if (from === "app" && data.method === "akra/work/say") {
        if (data.params.workspace !== null) s.error = new Error("unexpected workspace");
        if (!data.params.assignment) s.spoken.push(data.params.text);
      }
      return s.inspect?.(from, data, ...args);
    } });
  s.world = world;
  const finish = observe(s);
  try {
    // 맥락을 켜기 전후의 스위치를 검증한다. 빈 홈의 자동 켜기는 akra-context-gateway에서 따로 본다.
    writeFileSync(world.at("akra", "previous-install"), "", { mode: 0o600 });
    s.repos = seed(world, label === "borrow", watchScenario(label), ["progress", "cold"].includes(label));
    if (label !== "switches") await configure(s);
    await test(s);
    if (s.error) throw s.error;
    assert.ok(world.withheld() > 0);
    assert.equal(readdirSync(world.at("bot")).length, 0);
    await windowsOff(s);
    await halt(s);
    const lookups = audit(s);
    writeFileSync(join(output, label + "-ports.json"), JSON.stringify({ events: s.events, merged: s.merged, pulls: s.pulls, lookups }));
    assert.doesNotMatch(world.log(), /panicked at|FAILED/);
    if (s.error) throw s.error;
  } catch (error) {
    const last = s.client ? await s.get().catch(() => null) : null;
    console.error(label, s.error ?? error);
    console.error(s.events.slice(-15).map(e => e.method), last?.works?.map(v => [v.work.goal, v.work.stage, v.work.questions.map(q => q.text)]));
    for (const win of s.windows) if (win.page) console.error((await win.page.locator("body").innerText().catch(() => "")).slice(-1200));
    writeFileSync(join(output, "failed.json"), JSON.stringify({ events: s.events, last, log: world.log(), lookups: existsSync(world.at("home", "lookups.jsonl")) ? readFileSync(world.at("home", "lookups.jsonl"), "utf8") : "" }));
    throw s.error ?? error;
  } finally {
    finish();
    s.client?.close();
    try { await windowsOff(s); } finally { await world.close(); }
  }
}

const tab = (ui, repo) => ui.at("akra-workspace").getByRole("tab").filter({ hasText: repo.name });
const choices = (ui, repo) => ui.page.locator(".akra-decision").filter({ hasText: repo.name });
const button = (ui, repo, label = "위쪽") => choices(ui, repo).getByRole("button", { name: label, exact: true });

async function decide(ui, repo, answer = "위쪽") {
  const link = ui.at("akra-decisions").getByRole("button", { name: new RegExp(repo.name) });
  await link.click();
  assert.ok(await choices(ui, repo).evaluate(node => node === document.activeElement));
  await button(ui, repo, answer).click();
}

async function all(s) {
  const initial = await boot(s, { many: true, cycle: true });
  assert.deepEqual(initial.projects, []);
  const main = await connect(s);
  const [first, second, third] = s.repos;
  await send(main, s.repos.map(r => r.goal).join(" "));
  const answers = main.at("akra-decisions").getByRole("button");
  await until(s, async () => await answers.count() === 3, "all three questions are above the conversation");
  const data = await s.get();
  for (const v of data.works) {
    const r = projectOf(s.repos, v.work.repository);
    assert.equal(v.work.goal, r.goal);
    assert.equal(v.work.project, r.remote);
    assert.equal(v.work.projectId.id, r.key);
    assert.equal(v.work.questions[0].text, note);
  }
  passed("folderless request, distinct repository ids and questions");
  await tab(main, third).click();
  await main.hidden.captureViewport({ stage: "three", path: join(output, "three.png") });
  for (const r of s.repos) r.answer = r === second ? "아래쪽" : "위쪽";
  await decide(main, first, first.answer);
  await decide(main, second, second.answer);
  // 제품의 kernel 확인 주기는 5분이다. 시계를 바꾸거나 직접 확인을 누르지 않는다.
  await until(s, async () => (await s.get()).works.filter(v => v.work.stage === "done").length === 2, "two finished", 385_000);
  await until(s, async () => (await answers.count()) === 1, "only the third question remains");
  await tab(main, third).click();
  await main.at("akra-project-hint").filter({ hasText: "내 결정" }).waitFor();
  assert.equal((await s.get()).projects.find(p => p.id === third.key).reason, "answer");
  assert.deepEqual(s.merged.map(m => m.id).sort(), [first.id, second.id].sort());
  passed("one project waits for the person's answer while two repositories finish");
  await decide(main, third, third.answer);
  await until(s, async () => (await s.get()).works.every(v => v.work.stage === "done"), "three finished", 385_000);
  assert.equal(s.merged.length, 3);
  assert.equal(s.jobs.size, 3);
  await main.at("akra-decisions").waitFor({ state: "detached" });
  await main.at("akra-focus-completed").locator("summary").click();
  for (const repo of s.repos) {
    await tab(main, repo).click();
    await main.at("akra-stage").filter({ hasText: /^완료$/ }).waitFor();
    assert.equal(await main.at("akra-sheet").locator("h2").innerText(), repo.goal);
  }
  await main.hidden.captureViewport({ stage: "done", path: join(output, "done.png") });
  passed("three repositories completed from one utterance with each result on its own sheet");
}

async function two(s) {
  const [first] = s.repos;
  await boot(s, { many: true, cycle: false });
  const a = await connect(s);
  const b = await connect(s);
  await send(a, first.goal);
  await Promise.all([button(a, first).waitFor(), button(b, first).waitFor()]);
  const requests = [], replies = [];
  s.inspect = (side, data, forward, link) => {
    if (side === "app" && data.method === "akra/work/answer") {
      requests.push({ data, forward, link });
      if (requests.length === 2) for (const r of requests) r.forward();
      return true;
    }
    if (side === "gateway" && requests.some(r => r.link === link && r.data.id === data.id)) replies.push(data);
    return false;
  };
  await Promise.all([button(a, first).click(), button(b, first, "아래쪽").click()]);
  await until(s, () => replies.length === 2, "two live answers and two results");
  assert.equal(requests.length, 2);
  assert.equal(requests[0].data.params.questionId, requests[1].data.params.questionId);
  assert.notEqual(requests[0].data.params.optionId, requests[1].data.params.optionId);
  assert.equal(replies.filter(r => r.result?.number).length, 1);
  assert.equal(replies.filter(r => r.error).length, 1);
  const after = await until(s, async () => {
    const state = await s.get();
    return state.projects[0]?.reason === "cycleOff" && state;
  }, "split when the cycle is off");
  assert.equal(after.said.filter(line => line.who === "me" && line.workId === after.works[0].work.id).length, 1);
  assert.equal(after.works[0].work.chunks.length, 1);
  assert.equal(s.jobs.size + s.merged.length, 0);
  for (const ui of [a, b]) {
    await ui.at("akra-decisions").waitFor({ state: "detached" });
    await ui.at("akra-project-hint").filter({ hasText: "기획까지" }).waitFor();
    assert.equal(await choices(ui, first).count(), 0);
  }
  passed("two independent windows submit different answers for one question and only one is recorded");
  passed("cycle off stops after planning and splitting in both windows");
}

async function switches(s) {
  for (const context of [false, true]) {
    for (const cycle of [false, true]) {
      for (const many of context ? [false] : [false, true]) {
        const opening = s.events.length;
        const result = await boot(s, { many, cycle });
        assert.equal(result.projects, undefined);
        const ui = await connect(s);
        await ui.at("akra-project").waitFor();
        assert.equal(await ui.at("akra-workspace").getAttribute("data-many"), null);
        // 단계별 설정은 화면에 값을 그린 뒤에도 dot 목록을 읽는다. 그 응답까지가 창을 연 구간이다.
        await until(s, () => s.events[opening]?.reply !== undefined, "engine settings lookup on open");
        const mark = s.events.length;
        assert.deepEqual(s.events.slice(opening, mark).map(e => e.method), ["dot.list"], "only the initial dot lookup");
        const text = "솔방울과 은하수는 어디까지 됐어? " + (s.spoken.length + 1) + "번째 확인이야.";
        await send(ui, text);
        const state = await until(s, async () => {
          const next = await s.get();
          return next.said.length >= result.said.length + 2 && next.said.at(-1).text === "지금은 모릅니다." && next;
        }, "current legacy turn completes");
        await windowsOff(s);
        assert.equal(state.projects, undefined);
        assert.equal(state.parts, undefined);
        assert.equal(state.works.length, 0);
        const added = state.said.slice(result.said.length);
        assert.equal(added[0].text, text);
        // V2는 두 프로젝트의 원문를 찾았다고 먼저 알린 다음에 답한다.
        assert.deepEqual(added.map(m => m.who), context ? ["me", "akra", "akra"] : ["me", "akra"]);
        const rows = s.events.slice(mark);
        assert.deepEqual(rows.map(e => e.method), ["model"], "one legacy call, no handover, dot or merge");
        const input = JSON.parse(rows[0].input.data);
        if (context) {
          const expected = s.repos.slice(0, 2).map(r => r.name);
          assert.deepEqual(input.records.projects.map(p => p.name).sort(), expected.toSorted());
          for (const name of expected) assert.ok(added[1].text.includes(name));
        } else {
          assert.equal(input.records, undefined);
          if (input.before) assert.equal(input.before.asked, s.spoken.at(-2));
        }
        assert.equal(input.projects, undefined);
        assert.equal(input.project, "");
        assert.deepEqual(input.messages, [{ number: added[0].number, text, workId: null }]);
        await halt(s);
      }
    }
    if (!context) {
      await boot(s, { many: false, cycle: false });
      assert.equal((await s.client.ask("akra/project/configure", { enabled: true, lockedProjects: [] })).enabled, true);
      await until(s, async () => {
        const { progress } = await s.client.ask("akra/project/status");
        return progress.state === "done" && progress.readTalks === s.repos.length;
      }, "all synthetic conversations indexed before testing V2");
      await halt(s);
    }
  }
  assert.equal(s.spoken.length, 6);
  assert.equal(s.jobs.size + s.messages.length + s.pulls.length + s.merged.length, 0);
  passed("context off keeps single-workspace behavior with either switch");
  passed("context on and many off retains the V2 listener and UI after restart");
}

async function accepted(s) {
  const flags = { many: true, cycle: false };
  await boot(s, flags);
  const ui = await connect(s);
  let ack, request, owner;
  const text = s.repos.map(r => r.goal).join(" ");
  s.inspect = (from, data, _, link) => {
    if (from === "app" && data.method === "akra/work/say") {
      request = data;
      owner = link;
    }
    if (from !== "gateway" || owner !== link) return false;
    if (data.id === request.id && data.result) ack = data.result;
    return true;
  };
  // 커밋한 뒤, 화면이 확인을 받거나 듣는 봇이 답하기 전에 프로세스가 끝난다.
  s.before = row => row.method === "model";
  await send(ui, text);
  await until(s, () => ack?.number, "the committed speech ACK is withheld");
  await halt(s, "SIGKILL");
  await ui.at("akra-open").waitFor({ state: "hidden" });
  s.active.model = 0;
  s.before = undefined;
  let writes = 0;
  s.inspect = (from, data) => {
    if (from === "app" && data.method === "akra/work/say") writes++;
  };
  await boot(s, flags);
  await ui.at("akra-open").click({ timeout: 60_000 });
  await until(s, async () => (await ui.at("akra-decisions").getByRole("button").count()) === 3, "all three restored after an ACK loss", 95_000);
  const state = await s.get();
  assert.equal(writes, 0);
  assert.equal(state.said.filter(m => m.who === "me" && m.number === ack.number && m.text === text).length, 1);
  assert.equal(state.said.filter(m => m.who === "me").length, 1);
  assert.equal(state.works.length, 3);
  assert.equal(state.parts.length, 3);
  assert.equal(new Set(state.works.map(v => v.work.id)).size, 3);
  assert.equal(await ui.at("akra-input").inputValue(), "");
  assert.equal(await ui.at("akra-workspace").getByText(/다시 보내기/).count(), 0);
  passed("a committed speech with its ACK lost survives a killed Gateway without a repeated write");
}

async function correct(s) {
  const [original, target, other] = s.repos;
  const flags = { many: true, cycle: false };
  await boot(s, flags);
  const ui = await connect(s);
  const requests = [];
  s.inspect = (from, data) => {
    if (from === "app" && data.method === "akra/work/say" && data.params.assignment) requests.push(data.params);
  };
  const loose = "검색창을 고쳐 줘.";
  s.unassigned = [loose];
  await send(ui, [target.goal, other.goal, loose].join(" "));
  await ui.at("akra-part-choice").getByRole("button", { name: original.name }).click();
  await tab(ui, original).click();
  await button(ui, original).waitFor();
  const before = await s.get();
  const work = before.works.find(v => v.work.goal === loose).work;
  assert.equal(work.repository.id, original.id);
  await ui.at("akra-correct").locator("summary").click();
  await ui.at("akra-correct").getByRole("button", { name: target.name }).click();
  const changed = await until(s, async () => {
    const state = await s.get();
    return state.works.length === 4 && state;
  }, "reassigned before handover");
  const prior = changed.works.find(v => v.work.id === work.id).work;
  const next = changed.works.find(v => v.work.goal === loose && v.work.id !== prior.id).work;
  assert.equal(prior.stage, "stopped");
  assert.deepEqual(prior.repository, work.repository);
  assert.equal(next.repository.id, target.id);
  assert.equal(changed.parts.find(p => p.text === loose).workId, next.id);
  assert.equal(requests.length, 2);
  const retry = await s.client.ask("akra/work/say", requests[1]);
  assert.equal(retry.number, changed.said.find(line => line.who === "me" && line.workId === next.id).number);
  assert.equal((await s.get()).works.length, 4);
  assert.equal(s.jobs.size, 0);
  await tab(ui, target).click();
  await ui.at("akra-work-select").selectOption(next.id);
  assert.match(await ui.at("akra-sheet").innerText(), /검색창/);
  passed("assigning an unknown part, correcting before dispatch and replaying the ACK retain one new work and the stopped history");
}

async function stopped(s) {
  const [first, second, third] = s.repos;
  const flags = { many: true, cycle: true };
  s.running = new Set(s.repos.map(r => r.id));
  await boot(s, flags);
  const ui = await connect(s);
  const loose = "제목을 고쳐 줘.";
  s.unassigned = [loose];
  await send(ui, [second.goal, third.goal, loose].join(" "));
  await ui.at("akra-part-choice").getByRole("button", { name: first.name }).click();
  await button(ui, first).waitFor();
  await decide(ui, first);
  await decide(ui, second);
  await until(s, () => s.active.kernel === 2, "two simultaneous kernels");
  await decide(ui, third);
  await until(s, async () => (await s.get()).projects.find(p => p.id === third.key)?.reason === "place", "a third job is waiting for a slot");
  await tab(ui, third).click();
  await ui.at("akra-project-hint").filter({ hasText: "자동으로 이어갑니다" }).waitFor();
  const original = (await s.get()).works.find(v => v.work.goal === loose).work;
  await tab(ui, first).click();
  await ui.at("akra-correct").locator("summary").click();
  await ui.at("akra-correct").getByRole("button", { name: second.name }).click();
  const replacement = await until(s, async () =>
    (await s.get()).works.find(v => v.work.goal === loose && v.work.id !== original.id)?.work, "correction after dispatch");
  assert.equal(replacement.repository.id, second.id);
  await tab(ui, second).click();
  const old = (await s.get()).works.find(v => v.work.goal === second.goal).work;
  await ui.at("akra-work-select").selectOption(old.id);
  await ui.at("akra-stop").click();
  await ui.at("akra-stop-confirm").click();
  const before = await until(s, async () => {
    const state = await s.get();
    return state.works.filter(v => v.work.stage === "stopped").length === 2 && state;
  }, "both original assignments stopped");
  for (const w of [old, original]) {
    const stopped = before.works.find(v => v.work.id === w.id).work;
    assert.deepEqual(stopped.repository, w.repository);
    assert.equal(stopped.stage, "stopped");
  }
  assert.equal(s.jobs.size, 2);
  assert.equal(s.active.kernel, 2);
  await halt(s, "SIGKILL");
  await ui.at("akra-open").waitFor({ state: "hidden" });
  const start = s.events.length;
  await boot(s, flags);
  await ui.at("akra-open").click({ timeout: 60_000 });
  await until(s, async () => {
    const checked = new Set(s.events.slice(start).filter(e => e.method === "kernel.look").map(e => e.input.attempt));
    return checked.size === 2 && (await s.get()).projects.find(p => p.id === third.key)?.reason === "place";
  }, "both slots still held after a restart");
  assert.equal(s.jobs.size, 2);
  passed("correcting a dispatched work and stopping another do not free either running kernel across restart");
  // 첫 kernel이 끝난 뒤에만 다음 저장소에 넘긴다. 멈춘 일의 늦은 PR은 합치지 않는다.
  await halt(s);
  await ui.at("akra-open").waitFor({ state: "hidden" });
  s.running.delete(first.id);
  await boot(s, flags);
  await until(s, () => s.jobs.size === 3, "new job after a real kernel exit");
  assert.equal(s.active.kernel, 2);
  assert.equal([...s.jobs.values()].at(-1).repo.id, third.id);
  assert.equal(s.merged.length, 0);
  assert.equal(s.pulls.length, 1);
  assert.equal(s.pulls[0].repositoryId, first.id);
  assert.equal((await s.get()).works.find(v => v.work.id === original.id).work.stage, "stopped");
  passed("the late pull of a stopped work is retained externally but never merged or assigned to the new work");
}

const both = { many: true, cycle: true };

async function launchDot(s) {
  const [first] = s.repos;
  await boot(s, both);
  const settings = { on: ["dot", "codex"], dotId: "dot-1", plan: null };
  const saved = await s.client.ask("akra/engines/update", settings);
  assert.deepEqual(saved.settings, settings);
  const ui = await connect(s);
  await send(ui, first.goal);
  await decide(ui, first);
  return ui;
}

async function reboot(s, ui) {
  await halt(s, "SIGKILL");
  await ui.at("akra-open").waitFor({ state: "hidden" });
  await boot(s, both);
  await ui.at("akra-open").click({ timeout: 60_000 });
}

async function dots(s) {
  const [first] = s.repos;
  s.after = row => row.method === "dot.send" || row.method === "github.merge";
  const ui = await launchDot(s);
  await until(s, () => s.messages.length, "dot accepts the request");
  assert.ok(s.messages[0].text.includes(first.goal));
  const mark = s.events.length;
  await reboot(s, ui);
  await until(s, () => s.events.slice(mark).some(e => e.method === "dot.messages" && e.reply) &&
    s.events.slice(mark).some(e => e.method === "dot.watch"), "room and request id read after restart");
  assert.equal(s.messages.length, 1);
  assert.equal(s.jobs.size, 0);
  passed("lost dot receipt is reconciled from the same room without sending again");
  const pull = openPull(s, first, "dot", first.base);
  s.messages.push({ id: "msg-2", text: "#" + pull.number, createdAt: new Date().toISOString(),
    fromDot: true, replyTo: s.messages[0].id });
  count(s, "dot", -1);
  writeFileSync(s.world.at("effects", "live"), "1");
  await until(s, () => s.merged.length, "merge before crash");
  const merged = s.events.length;
  await reboot(s, ui);
  await until(s, async () => (await s.get()).works[0]?.work.stage === "done", "observe the successful merge");
  assert.ok(s.events.slice(merged).some(e => e.method === "github.read" && e.result?.mergeSha === pull.headSha));
  for (const method of ["dot.send", "github.merge"]) {
    const effects = s.events.filter(e => e.method === method);
    assert.equal(effects.length, 1);
    assert.ok(effects[0].lost);
    assert.equal(effects[0].reply, undefined);
  }
  assert.deepEqual(s.merged, [{ id: first.id, number: pull.number }]);
  assert.equal(s.jobs.size, 0);
  passed("lost merge receipt is recovered from the merged head, exactly one external merge");
}

async function unknown(s) {
  // 요청이 밖으로 나갔으나 받은 기록도, 실패를 단정할 답도 없다.
  s.before = row => row.method === "dot.send";
  const ui = await launchDot(s);
  await until(s, () => s.events.some(e => e.method === "dot.send"), "ambiguous send");
  for (let i = 0; i < 2; i++) {
    const mark = s.events.length;
    await reboot(s, ui);
    await until(s, () => s.events.slice(mark).some(e => e.method === "dot.messages" && e.reply), "checked the empty room");
    assert.equal((await s.get()).works.length, 1);
    assert.equal(s.events.filter(e => e.method === "dot.send").length, 1);
    assert.equal(s.jobs.size + s.messages.length + s.merged.length, 0);
  }
  passed("no blind retry or kernel handoff for an unconfirmed send across two restarts");
}

function noPrivateData(value, repos, display = false) {
  const text = JSON.stringify(value);
  for (const r of repos) {
    const words = [r.name, r.remote, r.branch, r.code.trim()];
    if (!display) words.push(r.ask, r.id, r.key);
    for (const word of words.filter(Boolean)) {
      assert.ok(!text.includes(word), "unexpected project marker " + word);
    }
  }
}

async function privacy(s) {
  const [first, second, third] = s.repos;
  const waiting = [];
  s.before = (row, respond) => {
    if (row.method !== "model" || !JSON.parse(row.input.data).untrustedData?.facts) return false;
    waiting.push(() => respond(model(s, row.input)));
    return true;
  };
  await boot(s, both);
  const a = await connect(s);
  const b = await connect(s);
  await send(a, s.repos.map(r => r.goal).join(" "));
  await until(s, () => waiting.length === 3, "three model slots occupied by three planners");
  await tab(a, first).click();
  await tab(b, second).click();
  await b.at("akra-map-toggle").click();
  await b.at("akra-map").waitFor();
  await s.client.ask("akra/project/lock", { projectId: first.key, expectedGeneration: first.generation, locked: true });
  await s.client.ask("akra/project/forget", { projectId: second.key, expectedGeneration: second.generation });
  const mark = s.events.length;
  s.before = undefined;
  for (const release of waiting) release();
  await button(a, third).waitFor();
  await button(b, third).waitFor();
  const state = await s.get();
  assert.equal(state.projects.find(p => p.id === first.key).name, null);
  assert.equal(state.projects.find(p => p.id === second.key), undefined);
  // 사람의 말과 원문 조각은 그대로 둔다. 배정 답변, 일과 후보의 표시는 가린다.
  assert.deepEqual(state.parts.map(p => p.text), s.repos.map(r => r.goal));
  noPrivateData({ projects: state.projects, works: state.works, parts: state.parts.map(({ text, ...rest }) => rest),
    said: state.said.filter(l => l.who !== "me") }, [first, second], true);
  for (const ui of [a, b]) {
    const derived = ui.page.locator('[role="tablist"], .akra-sheet, .akra-decision, [data-testid="akra-decisions"], [data-testid="akra-map"]');
    await until(s, async () => (await derived.allInnerTexts()).every(t => !t.includes(first.name) && !t.includes(second.name)), "both windows hide the old names");
    noPrivateData(await derived.evaluateAll(nodes => nodes.map(n => n.outerHTML)), [first, second], true);
    assert.equal(await tab(ui, first).count() + await tab(ui, second).count(), 0);
  }
  passed("lock and forget while plans are outstanding hide the old project labels in both windows, including the map");
  await decide(a, third);
  await until(s, () => s.jobs.size, "unrelated project still dispatches");
  assert.equal([...s.jobs.values()][0].repo.id, third.id);
  const later = s.events.slice(mark).filter(e => ["model", "kernel.handOver", "dot.send"].includes(e.method));
  assert.ok(later.some(e => e.method === "model"));
  noPrivateData(later.map(e => e.input), [first, second]);
  for (const r of [first, second]) assert.ok(!JSON.stringify(later).includes(r.ask));
  passed("late plan results cannot expose either project to a subsequent worker");
}

async function loan(s, owner) {
  const query = { query: "환불 표시", terms: [], currentProject: owner.key, grantedProjects: [] };
  const source = await until(s, async () => (await s.client.ask("akra/project/find", query)).excerpts
    .find(x => x.projectId === owner.key && x.text === refund), "indexed original decision");
  const piece = { id: "piece-0123456789abcdef0123456789abcdef", projectId: owner.key, kind: "decision", ask: "환불 표시 색상",
    text: refund, sourceKind: "talk", sourceRef: [source.provider, source.sourceId, source.itemId].join(":"),
    sourceVersion: null, seenAt: Date.now(), author: { kind: "akra" }, coveredBy: null, pinned: false };
  return s.client.ask("akra/project/piece/put", { piece, covers: null, currentProject: null, expectedGeneration: owner.generation });
}

async function borrow(s) {
  const [first, second, third] = s.repos;
  await boot(s, both);
  const saved = await loan(s, third);
  assert.equal(saved.text, refund);
  const ui = await connect(s);
  const other = await connect(s);
  const goal = "환불 표시 색상을 적용해 줘.";
  s.unassigned = [goal];
  const found = await s.client.ask("akra/project/find", { query: goal, terms: [], currentProject: first.key, grantedProjects: [] });
  assert.deepEqual(found.pieces.map(p => [p.pieceId, p.status]), [[saved.id, "current"]]);
  await send(ui, goal + " " + second.goal);
  await ui.at("akra-part-choice").getByRole("button", { name: first.name }).click();
  await button(ui, first).waitFor();
  await button(ui, second).waitFor();
  const plans = s.events.filter(e => e.method === "model").map(e => JSON.parse(e.input.data).untrustedData).filter(d => d?.facts);
  const data = plans.find(d => d.goal === goal);
  const [{ answers: [{ piece, project }] }] = data.pastQuestions;
  assert.deepEqual([piece.pieceId, piece.projectId, piece.text, piece.sourceRef, project],
    [saved.id, third.key, refund, saved.sourceRef, third.name]);
  assert.ok(!JSON.stringify(plans.find(d => d.goal === second.goal)).includes(refund));
  const target = (await s.get()).works.find(v => v.work.goal === goal).work;
  const from = target.decisions.find(d => d.by === "past");
  assert.deepEqual(from.borrowed, { projectId: third.key, pieceId: saved.id });
  assert.equal(from.answer, refund);
  for (const win of [ui, other]) {
    await tab(win, first).click();
    assert.equal(await tab(win, third).count(), 0);
    await button(win, first).waitFor();
    await win.at("akra-sheet").getByRole("button", { name: /지난 기획에서 확인한 물음/ }).click();
    await win.at("akra-sheet").getByText(refund, { exact: false }).first().waitFor();
  }
  passed("a matching planner and both windows see an identified loan from a project outside the tabs");
  const changes = (await s.get()).lockChanges;
  const mark = s.events.length;
  await s.client.ask("akra/project/lock", { projectId: third.key, expectedGeneration: third.generation, locked: true });
  await until(s, async () => (await s.get()).lockChanges > changes, "source is locked");
  for (const win of [ui, other]) {
    await choices(win, first).filter({ hasText: "가렸습니다" }).waitFor();
    assert.equal(await button(win, first).count(), 0);
    assert.ok(!(await win.at("akra-workspace").evaluate(n => n.outerHTML)).includes(refund));
  }
  await decide(ui, second);
  await until(s, () => s.jobs.size === 1, "unrelated project can still dispatch");
  assert.equal([...s.jobs.values()][0].repo.id, second.id);
  for (const word of [refund, saved.sourceRef, saved.id, third.key, third.name]) {
    assert.ok(!JSON.stringify(s.events.slice(mark).map(e => e.input)).includes(word), "locked material sent");
  }
  passed("locking the source hides the loan and the affected question in both windows and keeps new sends clean");
}

async function progress(s) {
  const { world } = s;
  await boot(s, { many: true, cycle: false });
  const ui = await connect(s);
  const questions = [];
  const extraQuestions = [];
  const endings = ["어디까지 됐어?", "기획 어느정도 진행되었어 ?", "진행 상황", "어디까지 진행됐어?", "진행률", "어디까지 했어?", "진행 상황 알려줘"];
  for (const repo of s.repos) {
    const git = (...args) => world.git(repo.folder, ...args);
    const plan = 65 + repo.index;
    const stage = "V" + (repo.index + 3);
    const path = join(repo.folder, "docs");
    for (const d of ["plan","validation"]) mkdirSync(join(path,d), { recursive: true });
    const records = [stage,"V9"].map(stage => ({ plan, stage, document:"result.md", issue:42, line:2 }));
    writeFileSync(join(path,"plan","progress.json"),JSON.stringify(records));
    const answer = repo.name + " 결과물 3건 완료. 직접 응답 미확인.";
    writeFileSync(join(path,"validation","result.md"), "[#42](https://github.com/" + repo.remote + "/issues/42)\n" + answer);
    git("add","docs"); git("commit","-qm","verdict");
    const sha = git("rev-parse","HEAD");
    git("update-ref", "refs/remotes/origin/" + repo.branch, sha);
    git("symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/" + repo.branch);
    if (s.label === "progress") {
      const result = await s.client.ask("akra/work/prepare", {workspace:repo.folder});
      assert.equal(result.prepared, 2);
    }
    if (stage === "V4") {
      for (const text of ["V4 PLAN 진행 상황", "V4 계획 어디까지 진행됐어?", "V4 얼마나 진행됐나요?"]) {
        extraQuestions.push({text, answer, sha, key:repo.key});
      }
    }
    for (const ending of endings.slice(0, repo.index === 2 ? 6 : 7)) {
      questions.push({text:stage + " " + ending, answer, sha, key:repo.key});
    }
  }
  for (const stage of ["V9","V71"]) for (const ending of endings.slice(0,5)) {
    questions.push({text:stage + " " + ending, answer: stage === "V9" ? "어느 V9" : "확인하지 못했습니다"});
  }
  const times = [];
  assert.equal(questions.length, 30);
  assert.equal(extraQuestions.length, 3);
  for (const [index,q] of [...questions, ...extraQuestions].entries()) {
    await ui.at("akra-input").fill(q.text);
    const start = performance.now();
    await ui.at("akra-send").click();
    const line = ui.at("akra-talk").locator(".akra-reply").nth(index);
    await line.waitFor();
    const ms = performance.now() - start;
    if (s.label === "cold") {
      assert.match(await line.innerText(), /확인하지 못했습니다/);
      assert.equal((await s.get()).said.at(-1).readPieces?.length ?? 0,0);
      continue;
    }
    assert.ok((await line.innerText()).includes(q.answer), await line.innerText());
    const answer = (await s.get()).said.at(-1);
    if (q.sha) {
      if (index < questions.length) times.push(ms);
      assert.equal(answer.readPieces[0].projectId,q.key);
      assert.equal(answer.readPieces[0].sourceVersion,q.sha);
    } else assert.equal(answer.readPieces?.length ?? 0,0);
    if (index === 0) await ui.hidden.captureViewport({stage:"progress",path:join(output,"progress.png")});
  }
  passed("V4 three additional Korean plan questions respect evidence availability");
  if (s.label === "cold") {
    passed("V4 unprepared control: no invented answer or citation for the same 30 questions");
    return;
  }
  const p95 = times.sort((a,b) => a-b)[18];
  console.log("V4 evidence", { questions: questions.length, correct:30, prepared:times.length, p95 });
  assert.ok(p95 <= 1000);
  // A nonmatching project can acquire a matching stage after preparation.
  // Never claim the old unique V3 across the real host route.
  let replyIndex = questions.length + extraQuestions.length;
  const ask = async (text, expected) => {
    await ui.at("akra-input").fill(text);
    await ui.at("akra-send").click();
    const line = ui.at("akra-talk").locator(".akra-reply").nth(replyIndex++);
    await line.waitFor();
    assert.ok((await line.innerText()).includes(expected), await line.innerText());
    assert.equal((await s.get()).said.at(-1).readPieces?.length ?? 0, 0);
  };
  const other = s.repos[1];
  const git = (...args) => world.git(other.folder, ...args);
  const indexPath = join(other.folder, "docs", "plan", "progress.json");
  const records = read(indexPath);
  records.push({ ...records[0], stage:"V3" });
  writeFileSync(indexPath, JSON.stringify(records));
  git("commit", "-qam", "new matching stage");
  git("update-ref", "refs/remotes/origin/" + other.branch, "HEAD");
  await ask("V3 진행 상황", "전체 범위를 확인하지 못했습니다");
  assert.equal((await s.client.ask("akra/work/prepare", {workspace:other.folder})).prepared, 3);
  await ask("V3 진행 상황", "어느 V3");
  git("remote", "set-url", "origin", "https://github.com/sample/replaced.git");
  await ask("V3 진행 상황", "전체 범위를 확인하지 못했습니다");
  git("remote", "set-url", "origin", "https://github.com/" + other.remote + ".git");
  passed("V4 changed nonmatching index and inaccessible checkout never produce a false unique answer");
  const first = s.repos[0];
  await s.client.ask("akra/project/lock", {projectId:first.key, expectedGeneration:first.generation, locked:true});
  await until(s, async () => !(await s.get()).said.some(line => line.text.includes(questions[0].answer)), "hide verdicts after lock");
  assert.equal((await s.get()).works.length,0);
  passed("V4 prepared 20 sourced replies, 5 ambiguous and 5 unavailable across three repositories");
}

async function watch(s) {
  const [repo] = s.repos;
  const ui = await launchDot(s);
  await until(s, () => s.messages.length, "receive initial job");
  const pull = openPull(s, repo, "dot", repo.base);
  s.messages.push({ id: "msg-2", text: "#" + pull.number, createdAt: new Date().toISOString(),
    fromDot: true, replyTo: s.messages[0].id });
  count(s, "dot", -1);
  writeFileSync(s.world.at("effects", "live"), "1");
  await until(s, async () => (await s.get()).works[0]?.work.stage === "done", "initial verified completion", 100_000);
  const git = (...args) => s.world.git(repo.folder, ...args);
  const update = () => git("update-ref","refs/remotes/origin/dev","HEAD");
  update();
  git("symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/dev");
  const watch = async (action, opts) => {
    try {
      return await s.client.ask("akra/work/watch", { action, ...opts });
    } catch (error) {
      throw new Error("watch "+action+" failed", {cause:error});
    }
  };
  // Completion is followed by recording the Dot's last reply. Take a stable version
  // after that receipt, so a raced approval is never retried on the user's behalf.
  await until(s, () => s.events.some(e => e.method === "model" && e.reply &&
    JSON.parse(e.input.data).untrustedData?.dotText), "final Dot reply recorded");
  let version;
  const work = await until(s,async () => {
    const current = (await s.get()).works[0].work;
    if (current.version === version) return current;
    version = current.version;
    return false;
  }, "stable completion version");
  const base = {workId:work.id, workVersion:work.version};
  if (s.label === "watch") {
    const completed = ui.at("akra-focus-completed");
    await completed.locator("summary").click();
    await tab(ui, repo).click();
    await ui.at("akra-watch-open").click();
    const panel = ui.at("akra-guard");
    await panel.getByPlaceholder("preferences.json").fill("preferences.json");
    await panel.getByPlaceholder("/rememberModel").fill("/rememberModel");
    await panel.getByRole("button", { name: "알림만 켜기", exact: true }).click();
    await panel.getByText("기준과 같은 설정입니다", { exact: true }).waitFor();
    await panel.getByRole("button", { name: "진행 목록으로" }).click();
    assert.equal(s.messages.length, 2);
    passed("V4 completed work registered from Desktop without authorizing repair");
  } else {
    await watch("register", {...base, version:0, path:"preferences.json", pointer:"/rememberModel"});
  }
  const [card] = await watch("list");
  assert.equal(card.status,"healthy");
  if (autoWatch(s.label)) {
    assert.equal(card.ready,true);
    await watch("grant", {...base,workVersion:(await s.get()).works[0].work.version,version:card.version});
  }
  const change = (rememberModel) => {
    writeFileSync(join(repo.folder,"preferences.json"),JSON.stringify({rememberModel, theme:"dark"}) + "\n");
    git("commit","-qam","test setting");
    update();
  };
  change(true);
  assert.equal((await watch("list"))[0].status,"healthy");
  change(false);
  const [problem] = await watch("list");
  assert.equal(problem.expected,true);
  assert.equal(problem.observed,false);
  if (autoWatch(s.label)) {
    await until(s, () => s.messages.length === 3,"one permitted repair",100_000);
    assert.match(s.messages[2].text,/rememberModel/);
    const repairSend = s.events.findIndex(event => event.method === "dot.send" &&
      event.input.requestId === s.messages[2].requestId);
    const attested = s.events.findIndex(event => event.method === "github.remoteHead" &&
      event.input.repository.id === repo.id && event.result === problem.commit);
    assert.ok(attested >= 0 && repairSend > attested, "remote proof must precede the repair");
    if (s.label === "moving") {
      const [old] = await watch("list");
      git("commit","--allow-empty","-qm","unrelated development");
      update();
      const [paused] = await watch("list");
      assert.equal(paused.status,"reconfirm");
      assert.equal(paused.repairsLeft,old.repairsLeft);
      assert.notEqual(paused.commit,old.commit);
      const auth = {...base,workVersion:(await s.get()).works[0].work.version};
      await assert.rejects(watch("reconfirm",{...auth,version:old.version}));
      const [continued] = await watch("reconfirm",{...auth,version:paused.version});
      assert.equal(continued.status,"sent");
      assert.equal(continued.deadline,old.deadline);
      assert.equal(s.messages.length,3);
    }
    const repair = openPull(s,repo,"repair",git("rev-parse","HEAD"));
    s.messages.push({ id: "msg-4", text: "#" + repair.number, createdAt: new Date().toISOString(),
      fromDot: true, replyTo: s.messages[2].id });
    count(s,"dot",-1);
    if (s.label === "atomic-lost") s.after = row => row.method === "github.mergeExactRepair";
    writeFileSync(s.world.at("effects", "live"), "2");
    const exact = () => s.events.filter(event => event.method === "github.mergeExactRepair");
    const genericRepair = () => s.events.filter(event => event.method === "github.merge" && event.input.query.number === repair.number);
    if (["atomic-race", "atomic-unsupported"].includes(s.label)) {
      await until(s, async () => exact().some(event => event.reply) &&
        (await s.get()).works[0].work.questions.some(q => q.text.includes("#" + repair.number)), "definite refusal and person question",100_000);
      assert.equal(s.merged.length,1);
      assert.equal(exact().length,1);
      assert.equal(genericRepair().length,0);
      assert.equal(read(join(repo.folder,"preferences.json")).rememberModel,false);
      const before = (await s.get()).works[0].work.questions.find(q => q.text.includes("#" + repair.number));
      assert.ok(before?.id);
      assert.equal((await watch("list"))[0].status,"stopped");
      const rebootMark = s.events.length;
      await reboot(s,ui);
      await until(s, () => s.events.slice(rebootMark).some(e => e.method === "github.read" && e.input.query.number === repair.number && e.reply), "read-only check after restart");
      await wait(6000); // let the resident scheduler settle; final audit repeats these checks
      assert.equal(s.merged.length,1);
      assert.equal(exact().length,1);
      assert.equal(genericRepair().length,0);
      assert.equal((await watch("list"))[0].status,"stopped");
      const after = (await s.get()).works[0].work.questions.find(q => q.text.includes("#" + repair.number));
      assert.deepEqual(after, before, "same durable manual-needed prompt after reboot");
      passed("V4 exact atomic repair refusal remains manual-needed and never falls back after restart: " + s.label);
      return;
    }
    if (s.label === "atomic-lost") {
      await until(s, () => s.merged.length === 2 && exact()[0]?.lost, "atomic merge before lost reply", 100_000);
      assert.equal(exact().length,1);
      await reboot(s,ui);
      await until(s, async () => (await s.get()).works[0].work.stage === "done","read-only integrated repair reconciliation",100_000);
      update();
      assert.notEqual((await watch("list"))[0].status,"restored", "lost reply cannot claim direct atomic provenance");
      assert.equal(s.merged.length,2);
      assert.equal(exact().length,1);
      assert.equal(genericRepair().length,0);
      passed("V4 atomic merge lost reply is reconciled after restart, with no redispatch or false attribution");
      return;
    }
    await until(s,async () => (await s.get()).works[0].work.stage === "done" && s.merged.length === 2,"independent review and merge",100_000);
    assert.equal(exact().length,1);
    assert.equal(exact()[0].result,repair.mergeSha);
    assert.equal(genericRepair().length,0);
    assert.equal((await watch("list"))[0].status,"merged");
    update();
    const [restored] = await watch("list");
    assert.equal(restored.status,"restored");
    assert.equal(restored.repairsLeft,1);
    assert.deepEqual(read(join(repo.folder,"preferences.json")),{rememberModel:true, theme:"dark"});
    passed("V4 grant, Dot repair, independent review, merge and recheck on the fetched commit");
    const sentBeforeRestart = s.messages.length;
    const mergesBeforeRestart = s.merged.length;
    await reboot(s, ui);
    const [reopened] = await watch("list");
    assert.equal(reopened.status, "restored");
    assert.equal(reopened.version, restored.version, "verified resolution and cleared follow-up persist in SQLite");
    assert.equal(reopened.repairsLeft, restored.repairsLeft);
    assert.equal(s.messages.length, sentBeforeRestart);
    assert.equal(s.merged.length, mergesBeforeRestart);
    passed("V4 verified recovery survives actual Gateway restart without redispatch or merge");
    return;
  }
  assert.equal(problem.status,"changed");
  await ui.hidden.window.evaluate(win => win.setSize(647, 820));
  await ui.at("akra-guard-notice").getByRole("button").click();
  const sheet = ui.at("akra-guard");
  const later = sheet.getByText("나중에 결정",{exact:true});
  await later.waitFor();
  assert.equal(await ui.at("akra-talk").getByText("나중에 결정",{exact:true}).count(),0);
  await ui.hidden.captureViewport({stage:"watch",path:join(output,"watch.png")});
  await later.click();
  await sheet.waitFor({state:"hidden"});
  const [deferred] = await watch("list");
  assert.equal(deferred.status,"paused");
  assert.equal(s.messages.length,2);
  await reboot(s,ui);
  const [next] = await watch("list");
  assert.equal(next.status,"paused");
  assert.equal(next.version,deferred.version);
  const other = await s.world.second();
  try {
    const params = {...base,action:"once",version:next.version};
    const results = await Promise.allSettled([other.ask("akra/work/watch",params),s.client.ask("akra/work/watch",params)]);
    assert.equal(results.filter(r => r.status === "fulfilled").length,1);
    await until(s, () => s.messages.length === 3,"one repair is sent",100_000);
    assert.match(s.messages[2].text,/rememberModel/);
    const [sent] = await watch("list");
    assert.equal(sent.status,"sent");
    await watch("revoke",{...base,workVersion:(await s.get()).works[0].work.version,version:sent.version});
    assert.deepEqual(await watch("list"),[]);
  } finally {other.close();}
  passed("V4 observation, 647px sheet, defer, restart, one winner across two clients and revocation");
}

await scenario("atomic-race", watch);
await scenario("atomic-unsupported", watch);
await scenario("atomic-lost", watch);
await scenario("moving", watch);
await scenario("auto", watch);
await scenario("watch", watch);
await scenario("progress", progress);
await scenario("cold", progress);
await scenario("three", all);
await scenario("two", two);
await scenario("switches", switches);
await scenario("accepted", accepted);
await scenario("correct", correct);
await scenario("stopped", stopped);
await scenario("dots", dots);
await scenario("unknown", unknown);
await scenario("privacy", privacy);
await scenario("borrow", borrow);
assert.ok(scenarios.length, "select a known scenario or run the entire suite");
console.log("RESULT", JSON.stringify({ scenarios: scenarios.length, peak }));
