// #2949: keyboard-only diff navigation, special file kinds, and old-side selection across display options.
// Shown +/- counts equal Git numstat, a rename shows both paths, and a changed line has inline spans.
// Real Git and Electron with a fake Gateway. No model turn starts.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { once } from "node:events";
import { chmod, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { promisify } from "node:util";
import { crc32, deflateSync } from "node:zlib";
import { _electron as electron } from "playwright-core";
import { observeHiddenWindow } from "./fixtures/hiddenWindow.mjs";
import { openDiffTools, pickView } from "./fixtures/reviewMenu.mjs";

const desktop = join(dirname(fileURLToPath(import.meta.url)), "../..");
const fake = await import(pathToFileURL(join(desktop, "test/fake-gateway/fakeGateway.ts")).href);
const root = await mkdtemp(join(tmpdir(), "akra-diff-kinds-"));
const moduleSource = await mkdtemp(join(tmpdir(), "akra-diff-kinds-module-"));
const evidence = resolve(process.env.AKRA_DIFF_EVIDENCE ?? join(desktop, "test-results", "diff-file-kinds"));
await mkdir(evidence, { recursive: true });
const run = promisify(execFile);
const until = async (ready, what) => {
  for (let tries = 0; tries < 60; tries += 1) { if (await ready()) return; await new Promise((resolve) => setTimeout(resolve, 250)); }
  assert.fail(what);
};
const gitEnv = { ...Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("GIT_"))), GIT_MASTER: "1" };
const gitIn = async (cwd, ...args) => (await run("git", ["-c", "user.name=Tester", "-c", "user.email=fixture@localhost.invalid",
  "-c", "commit.gpgsign=false", "-c", "core.fsmonitor=false", "-c", "protocol.file.allow=always", ...args], { cwd, windowsHide: true, env: gitEnv })).stdout;
const git = (...args) => gitIn(root, ...args);
const numbered = (name, count, edit = () => null) =>
  Array.from({ length: count }, (_, index) => edit(index + 1) ?? `const ${name}_${index + 1} = ${index + 1};`).join("\n") + "\n";

/** 한 가지 색의 PNG 이다. */
const png = (width, height, rgb) => {
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data]), size = Buffer.alloc(4), sum = Buffer.alloc(4);
    size.writeUInt32BE(data.length); sum.writeUInt32BE(crc32(body));
    return Buffer.concat([size, body, sum]);
  };
  const header = Buffer.from([0, 0, 0, 0, 0, 0, 0, 0, 8, 2, 0, 0, 0]);
  header.writeUInt32BE(width, 0); header.writeUInt32BE(height, 4);
  const row = Buffer.concat([Buffer.from([0]), ...Array.from({ length: width }, () => Buffer.from(rgb))]);
  return Buffer.concat([Buffer.from("89504e470d0a1a0a", "hex"), chunk("IHDR", header),
    chunk("IDAT", deflateSync(Buffer.concat(Array.from({ length: height }, () => row)))), chunk("IEND", Buffer.alloc(0))]);
};

await gitIn(moduleSource, "init", "-q", "-b", "main");
await writeFile(join(moduleSource, "inner.txt"), "first\n");
await gitIn(moduleSource, "add", "."); await gitIn(moduleSource, "commit", "-qm", "first");
await git("init", "-q", "-b", "main"); await git("config", "core.autocrlf", "false");
await writeFile(join(root, ".git", "info", "exclude"), "recording-*.jsonl\nprofile/\n");
await writeFile(join(root, "keys.ts"), numbered("line", 30));
await writeFile(join(root, "gone.txt"), numbered("gone", 3));
await writeFile(join(root, "image.bin"), "image\0old");
await writeFile(join(root, "screen.png"), png(300, 200, [200, 60, 60]));
await writeFile(join(root, "run.sh"), "echo run\n");
await writeFile(join(root, "big.txt"), "small\n");
await writeFile(join(root, "moved-old.txt"), numbered("moved", 10));
await git("add", "."); await git("submodule", "add", "-q", moduleSource, "module");
await git("commit", "-qm", "fixture");
const moduleOld = (await gitIn(join(root, "module"), "rev-parse", "HEAD")).trim();
await writeFile(join(root, "module", "inner.txt"), "second\n");
await gitIn(join(root, "module"), "commit", "-qam", "second");
const moduleNew = (await gitIn(join(root, "module"), "rev-parse", "HEAD")).trim();
await writeFile(join(root, "keys.ts"), numbered("line", 30, (line) => line === 5 || line === 20 ? `const NEW_${line} = true;` : null));
await rm(join(root, "gone.txt"));
await writeFile(join(root, "image.bin"), "image\0new");
await writeFile(join(root, "screen.png"), png(320, 200, [60, 120, 200]));
await writeFile(join(root, "added.png"), png(40, 30, [60, 160, 80]));
await writeFile(join(root, "broken.png"), "not\0a picture");
// Windows checkouts may ignore file modes, so the index carries the mode as well.
await chmod(join(root, "run.sh"), 0o755); await git("update-index", "--chmod=+x", "run.sh");
await writeFile(join(root, "big.txt"), Array.from({ length: 30_000 }, (_, index) => `big line ${index + 1} ${"x".repeat(40)}`).join("\n"));
await writeFile(join(root, "new.txt"), "fresh 1\nfresh 2\n");
await writeFile(join(root, "empty.txt"), "");
await git("mv", "moved-old.txt", "moved-new.txt");
await writeFile(join(root, "moved-new.txt"), numbered("moved", 10, (line) => line === 3 ? "const MOVED_3 = true;" : null));
// 화면의 줄 수와 같은 기준(HEAD ↔ 작업 트리)이다. 이름 바꾸기는 새 경로로 센다. 바이너리 "-" 는 표시하지 않는다.
const numstat = new Map();
for (let rest = (await git("diff", "HEAD", "--numstat", "-z")).split("\0"); rest.length > 1;) {
  const [added, removed, path] = rest.shift().split("\t");
  const target = path === "" ? (rest.shift(), rest.shift()) : path;
  if (added !== "-") numstat.set(target, `+${added} -${removed}`);
}
assert.equal(numstat.get("moved-new.txt"), "+1 -1");
// git 은 추적하지 않는 파일을 세지 않는다. 앱은 센다.
numstat.set("new.txt", "+2 -0").set("empty.txt", "+0 -0");
const indexBefore = await git("diff", "--cached");

const recordings = [];
for (const [index, source] of [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING].entries()) {
  const recording = join(root, `recording-${index}.jsonl`);
  await writeFile(recording, (await readFile(source, "utf8")).replaceAll("/work/example-app", root.replaceAll("\\", "/")));
  recordings.push(recording);
}
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, recordings);
const env = { ...process.env, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "profile") };
delete env.ELECTRON_RUN_AS_NODE;
const app = await electron.launch({ executablePath: process.env.AKRA_ELECTRON_EXECUTABLE ?? createRequire(import.meta.url)("electron"),
  args: [desktop], env });
let hidden;
try {
  const page = await app.firstWindow();
  hidden = await observeHiddenWindow(app, page);
  const { assertHidden, captureViewport } = hidden;
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await page.getByTestId("thread-entry").first().click();
  await page.getByTestId("review-toggle").click();
  const fileEntry = path => page.getByTestId("git-file").filter({ has: page.locator(`summary > code[title="${path}"]`) });
  await fileEntry("keys.ts").waitFor();

  // Keyboard only: path search opens the file, summary toggles it, content search and hunk buttons move.
  await page.getByLabel("변경 파일과 바뀐 줄 찾기").fill("keys");
  await page.getByLabel("변경 파일과 바뀐 줄 찾기").press("Enter");
  const keys = fileEntry("keys.ts");
  await keys.getByTestId("snapshot-diff").waitFor();
  // Opening the diff and moving focus in requestAnimationFrame complete separately.
  await page.waitForFunction(() => document.activeElement?.closest('[data-git-path]')?.getAttribute("data-git-path") === "keys.ts");
  assert.equal(await page.evaluate(() => document.activeElement?.closest('[data-git-path]')?.getAttribute("data-git-path")), "keys.ts");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => !document.querySelector('[data-git-path="keys.ts"] > details')?.open);
  await page.keyboard.press("Enter");
  const view = keys.getByTestId("snapshot-diff");
  await view.waitFor();
  await openDiffTools(page, keys);
  await view.getByLabel("고를 쪽").selectOption("old");
  const search = view.getByLabel("이 파일의 변경에서 찾기");
  await search.fill("line_");
  await search.press("Enter");
  assert.equal(await view.getByLabel("고를 첫 줄").inputValue(), "2");
  await search.press("Shift+Enter");
  assert.equal(await view.getByLabel("고를 첫 줄").inputValue(), "23");
  await search.fill("line_20 =");
  await search.press("Enter");
  assert.equal(await view.getByLabel("고를 첫 줄").inputValue(), "20");
  // An Enter that commits Korean IME composition must not move to another result.
  await search.fill("line_");
  await search.press("Enter");
  await search.dispatchEvent("keydown", { key: "Enter", isComposing: true, bubbles: true });
  assert.equal(await view.getByLabel("고를 첫 줄").inputValue(), "2");
  // The stepper sits in the file head. Its keys move between hunks and do not fold the file.
  await keys.getByRole("button", { name: "다음 변경", exact: true }).focus();
  await page.keyboard.press("Enter");
  await keys.getByText("변경 2/2", { exact: true }).waitFor();
  await page.keyboard.press("Enter");
  await keys.getByText("변경 1/2", { exact: true }).waitFor();
  assert.equal(await view.getByTestId("snapshot-context").count(), 0, "Moving to a change does not select lines.");
  console.log("STEP keyboard");

  // Old-side line 20 stays selected through split/unified, wrapping, and whitespace markers.
  await search.fill("line_20 =");
  await search.press("Enter");
  const snippet = view.getByTestId("snapshot-context");
  const selectedOld = async () => {
    await snippet.locator('[data-context-line="20"][data-selected="true"] code').filter({ hasText: /line_20/ }).waitFor();
    const rows = view.locator("[data-selected-line]");
    await rows.first().waitFor();
    return rows.evaluateAll(elements => elements.map(element => element.textContent?.trim()).filter(Boolean));
  };
  // A split row holds both sides; the old gutter keeps the selected file line.
  const splitOld = async () => {
    assert.ok((await selectedOld()).includes("const line_20 = 20;"));
    await view.locator('[data-deletions] [data-selected-line][data-column-number="20"]').first().waitFor();
  };
  const unifiedOld = async () => assert.deepEqual(await selectedOld(), ["20", "const line_20 = 20;"]);
  await splitOld();
  await pickView(page, "diff-style-toggle");
  await view.locator('[data-diff-style="unified"]').waitFor();
  await unifiedOld();
  await pickView(page, "diff-wrap-toggle");
  await view.getByLabel("공백 표시").press("Space");
  await unifiedOld();
  assert.equal(await view.getByLabel("고를 쪽").inputValue(), "old");
  await pickView(page, "diff-style-toggle");
  await view.locator('[data-diff-style="split"]').waitFor();
  await splitOld();
  await captureViewport({ path: join(evidence, "old-side-selection.png"), animations: "disabled", stage: "old-side-selection capture" });
  console.log("STEP selection");

  await page.getByLabel("변경 파일과 바뀐 줄 찾기").fill("");
  await pickView(page, "review-collapse-all");
  await page.waitForFunction(() => !document.querySelector('[data-testid="git-file"][open]'));
  // A file can be marked while folded. The filter then removes it and moves on to the next file.
  const unread = page.getByTestId("review-unread-only");
  await unread.click();
  await fileEntry("keys.ts").getByTestId("git-file-reviewed").click();
  await fileEntry("keys.ts").waitFor({ state: "detached" });
  await page.waitForFunction(() => document.activeElement?.closest("[data-git-path]"));
  await page.getByLabel("변경 파일과 바뀐 줄 찾기").fill("keys");
  await page.getByText("맞는 파일은 모두 보았습니다.", { exact: true }).waitFor();
  await page.getByLabel("변경 파일과 바뀐 줄 찾기").fill("no such file");
  await page.getByText("맞는 파일이나 바뀐 줄이 없습니다.", { exact: true }).waitFor();
  await page.getByLabel("변경 파일과 바뀐 줄 찾기").fill("");
  await unread.click();
  await fileEntry("keys.ts").getByTestId("git-file-reviewed").click();
  await fileEntry("keys.ts").locator('[data-testid="git-file-reviewed"][aria-pressed="false"]').waitFor();
  console.log("STEP unread filter");

  // 파일을 펼치지 않고 바뀐 줄에서 찾는다. Enter 는 다음 줄로 가고, 글을 쓰던 칸을 떠나지 않는다.
  const box = page.getByLabel("변경 파일과 바뀐 줄 찾기"), foundLines = page.getByTestId("found-lines");
  // Ctrl+F 는 보고 있던 곳에서 찾는다. 패널의 글을 누르면 초점은 어디에도 없다.
  const find = page.getByTestId("find-input"), findKey = () => page.keyboard.press("ControlOrMeta+KeyF");
  const focused = (field) => field.evaluate((element) => document.activeElement === element);
  await page.getByTestId("conversation").click({ position: { x: 5, y: 5 } });
  await findKey();
  assert.equal(await focused(find), true, "in the conversation the key opens its find bar");
  await page.keyboard.press("Escape");
  await fileEntry("keys.ts").scrollIntoViewIfNeeded();
  await page.getByTestId("review-location").click({ position: { x: 40, y: 2 } });
  await findKey();
  assert.deepEqual([await focused(box), await find.count()], [true, 0], "in the panel the key goes to its search");
  await page.getByTestId("composer-input").focus();
  await findKey();
  assert.equal(await focused(find), true, "back in the conversation the key opens its find bar again");
  await page.keyboard.press("Escape");
  const marked = (path) => page.evaluate((name) => Array.from([...document.querySelectorAll("[data-git-path]")].find((row) => row.dataset.gitPath === name)
    ?.querySelector("diffs-container")?.shadowRoot?.querySelectorAll("[data-selected-line]") ?? [], (cell) => cell.textContent).join(" "), path);
  await box.fill("_20");
  await foundLines.getByText("2줄 · 파일 1개", { exact: true }).waitFor();
  assert.deepEqual(await foundLines.locator(".found-line").evaluateAll((rows) => rows.map((row) => row.innerText.replace(/\s+/g, " "))),
    ["keys.ts:20 − const line_20 = 20;", "keys.ts:20 + const NEW_20 = true;"]);
  assert.deepEqual(await page.locator("[data-git-path]").evaluateAll((rows) => rows.map((row) => row.dataset.gitPath)), ["keys.ts"], "only files with the text stay in the list");
  await box.press("Enter");
  await foundLines.getByText("1/2줄 · 파일 1개", { exact: true }).waitFor();
  await until(async () => (await marked("keys.ts")).includes("line_20"), "the first match is marked");
  await box.press("Enter");
  await until(async () => (await marked("keys.ts")).includes("NEW_20"), "the second match is marked");
  await box.press("Shift+Enter");
  await foundLines.getByText("1/2줄 · 파일 1개", { exact: true }).waitFor();
  await box.press("Enter");
  await foundLines.getByText("2/2줄 · 파일 1개", { exact: true }).waitFor();
  assert.equal(await box.evaluate((input) => document.activeElement === input), true);
  assert.equal(await page.getByTestId("snapshot-context").count(), 0, "a match is shown, not selected");
  assert.equal(await box.evaluate((input) => { const { left, top } = input.getBoundingClientRect(); return document.elementFromPoint(left + 4, top + 4) === input; }), true, "the search stays in view");
  await captureViewport({ path: join(evidence, "found-lines.png"), animations: "disabled", stage: "found lines capture" });
  await box.fill("fresh 2");
  await foundLines.getByTitle("new.txt:2").click();
  await until(async () => (await marked("new.txt")).includes("fresh 2"), "a line of a new file opens that file");
  await box.fill("big line 29999");
  await foundLines.getByTitle("big.txt:29999").click();
  // 1 MB 를 넘는 파일은 줄도 원문도 보일 수 없다. 그 까닭을 말한다.
  await page.getByText("파일이 커서 29999번째 줄을 여기에서 보일 수 없습니다. 파일을 열어서 보세요.", { exact: true }).waitFor();
  // 줄이 적어도 1 MB 를 넘으면 뒤가 잘린다. 앞의 줄은 표시하고, 잘린 줄은 까닭을 말한다.
  await writeFile(join(root, "run.sh"), Array.from({ length: 2_000 }, (_, index) => `wide ${index + 1} ${"y".repeat(700)}`).join("\n"));
  await pickView(page, "review-refresh");
  await box.fill("wide 1999");
  await foundLines.getByTitle("run.sh:1999").click();
  await page.getByText("파일이 커서 1999번째 줄을 여기에서 보일 수 없습니다. 파일을 열어서 보세요.", { exact: true }).waitFor();
  await box.fill("wide 77 ");
  await foundLines.getByTitle("run.sh:77", { exact: true }).click();
  await until(async () => (await marked("run.sh")).includes("wide 77"), "a line that is drawn is marked");
  await writeFile(join(root, "run.sh"), "echo run\n");
  await pickView(page, "review-refresh");
  await box.fill("");
  await foundLines.waitFor({ state: "detached" });
  await pickView(page, "review-collapse-all");
  await page.waitForFunction(() => !document.querySelector('[data-testid="git-file"][open]'));
  console.log("STEP find in changed lines");
  const opened = async (path, wait) => {
    const entry = fileEntry(path);
    await entry.locator("summary").first().click();
    await wait(entry);
    return entry;
  };
  const gone = await opened("gone.txt", entry => entry.getByTestId("snapshot-diff").waitFor());
  assert.equal(await gone.getByLabel("고를 쪽").inputValue(), "old");
  await openDiffTools(page, gone);
  await gone.getByLabel("이 파일의 변경에서 찾기").fill("gone_2");
  await gone.getByLabel("이 파일의 변경에서 찾기").press("Enter");
  await gone.getByTestId("snapshot-context").locator('[data-context-line="2"][data-selected="true"]').waitFor();
  const note = async (path, text) => opened(path, entry => entry.getByText(text, { exact: true }).waitFor());
  for (const entry of [await note("image.bin", "바이너리 파일입니다."),
    await note("module", `하위 모듈(submodule) 커밋 변경: ${moduleOld} → ${moduleNew}`),
    await note("run.sh", "파일 모드만 바뀌었습니다: 100644 → 100755"),
    await note("empty.txt", "빈 파일입니다. 표시할 줄이 없습니다.")]) {
    assert.equal(await entry.getByTestId("snapshot-diff").count(), 0, "Rows without file lines must not be selectable.");
  }
  // 수정한 줄에는 단어 단위 강조(@pierre/diffs 의 data-diff-span)가 있다.
  await keys.locator("summary").first().click();
  await keys.getByTestId("snapshot-diff").locator("[data-diff-span]").first().waitFor();
  const spans = await keys.getByTestId("snapshot-diff").locator("[data-diff-span]").allTextContents();
  assert.ok(spans.some(text => text.includes("NEW_5")) && spans.some(text => text.includes("line_5")), JSON.stringify(spans));
  const moved = fileEntry("moved-new.txt");
  assert.deepEqual(await moved.locator("summary").first().locator(":scope > code").allTextContents(), ["moved-old.txt", "moved-new.txt"]);
  assert.match(await moved.locator("summary").first().textContent(), /moved-old\.txt → moved-new\.txt/);
  const shown = new Map(await page.getByTestId("git-file").evaluateAll(entries => entries.flatMap(entry => {
    const counts = entry.querySelector(":scope > summary .diff-counts");
    return counts ? [[entry.querySelector(":scope > summary code[title]").title, counts.textContent]] : [];
  })));
  assert.deepEqual(shown, numstat);
  const total = [...numstat.values()].map(text => text.match(/\d+/g).map(Number)).reduce(([a, r], [x, y]) => [a + x, r + y], [0, 0]);
  assert.equal(await page.getByTestId("review-toggle").locator(".counts").innerText(), `+${total[0]} −${total[1]}`);
  const big = await note("big.txt", "부분 표시: 앞 1 MB 만 읽었습니다. 그 뒤의 변경은 보이지 않습니다.");
  await big.getByTestId("git-diff-partial").filter({ hasText: "부분 표시" }).waitFor();
  const screen = await opened("screen.png", entry => entry.getByTestId("changed-pictures").waitFor());
  assert.deepEqual(await screen.locator("figcaption").allInnerTexts(), ["앞 · 300×200", "뒤 · 320×200"]);
  const sides = await screen.locator("figure").evaluateAll(all => all.map(each => each.getBoundingClientRect().toJSON()));
  assert.ok(sides.every(({ width }) => width >= 150) && sides[0].top === sides[1].top, "the two pictures stand side by side: " + JSON.stringify(sides));
  await screen.scrollIntoViewIfNeeded();
  await captureViewport({ path: join(evidence, "changed-pictures.png"), animations: "disabled", stage: "changed pictures capture" });
  await screen.getByTestId("changed-picture").first().click();
  const large = page.getByTestId("picture-view");
  await large.getByText("앞 · screen.png", { exact: true }).waitFor();
  await page.keyboard.press("ArrowRight");
  await large.getByText("뒤 · screen.png", { exact: true }).waitFor();
  await page.keyboard.press("Escape");
  await large.waitFor({ state: "detached" });
  // 다시 바뀐 그림은 새로 읽는다.
  await writeFile(join(root, "screen.png"), png(330, 200, [60, 120, 200]));
  await pickView(page, "review-refresh");
  await screen.getByText("뒤 · 330×200").waitFor();
  const added = await opened("added.png", entry => entry.getByTestId("changed-pictures").waitFor());
  assert.deepEqual(await added.locator("figcaption").allInnerTexts(), ["새 그림 · 40×30"]);
  await opened("broken.png", entry => entry.getByText("그림을 읽지 못했습니다.").waitFor());
  const fresh = await opened("new.txt", entry => entry.getByTestId("snapshot-diff").waitFor());
  assert.equal(await fresh.getByLabel("고를 쪽").inputValue(), "new");
  await fresh.locator("summary .diff-kind").filter({ hasText: "새 파일" }).waitFor();
  await gone.locator("summary .diff-kind").filter({ hasText: "삭제" }).waitFor();
  await gone.scrollIntoViewIfNeeded();
  await captureViewport({ path: join(evidence, "file-kinds.png"), animations: "disabled", stage: "file-kinds capture" });
  assert.equal(await git("diff", "--cached"), indexBefore);
  await assertHidden("file kinds complete");
  console.log("PASS keyboard search/file/hunk/collapse, IME-safe Enter, old-side selection across mode/wrap/whitespace, deleted/new/binary/submodule/mode/empty/partial labels, numstat counts, rename paths, inline spans");
} catch (error) {
  console.error(error);
  const page = await app.firstWindow();
  await writeFile(join(evidence, "failure.txt"), await page.locator("body").innerText());
  if (hidden) await hidden.captureViewport({ path: join(evidence, "failure.png"), animations: "disabled", timeout: 10_000, stage: "failure capture" }).catch((failure) => console.error(failure));
  throw error;
} finally {
  // Playwright disposes the app dispatcher on exit; keep the native process before closing windows.
  const child = app.process();
  const exited = once(child, "exit");
  for (const window of app.windows()) await window.close();
  // macOS keeps the app running after its last window closes.
  await Promise.race([exited, new Promise((resolveWait) => setTimeout(resolveWait, 10_000))]);
  if (child.exitCode === null) child.kill("SIGKILL");
  await gateway.close();
  await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 250 });
  await rm(moduleSource, { recursive: true, force: true, maxRetries: 5, retryDelay: 250 });
}
