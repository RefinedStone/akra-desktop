// 화면 시험 (#2383): 빌드한 앱을 가짜 Gateway 에 붙여 "설치된 스킬" 패널을 확인한다. 실제 codex, 턴, 네트워크는 쓰지 않는다.
// 홈 폴더와 앱 데이터는 임시 폴더이다: 사용자의 실제 `~/.claude` 와 `~/.codex` 는 읽지도 쓰지도 않는다.
// GitHub 은 main 의 `net.fetch` 를 바꿔 흉내 내고, 확인 창은 "바꾸기"를 누른 것으로 답한다.
// 흐름 (plan 63): 찾기 → 글 읽기 → 대화에 넣기 → 출처 연결 → 확인 → 변경 미리보기 → 적용 → 롤백 → 저장소 하나로 여러 개 연결. 창은 숨긴 채로 돌린다.
import { clickTool } from "./fixtures/toolMenu.mjs";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { _electron as electron } from "playwright-core";

const desktopDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const electronPath = createRequire(import.meta.url)("electron");
const fake = await import(pathToFileURL(join(desktopDir, "test/fake-gateway/fakeGateway.ts")).href);

const root = realpathSync(mkdtempSync(join(tmpdir(), "akra-skills-e2e-")));
const home = join(root, "home");
const write = (path, text) => {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, text);
};
const SKILL_V1 = "---\nname: caveman\n---\ncaveman v1\n";
const SKILL_V2 = "---\nname: caveman\nallowed-tools: Bash\n---\ncaveman v2\n";
const claudeCaveman = join(home, ".claude", "skills", "caveman");
const codexCaveman = join(home, ".codex", "skills", "caveman");
const pluginHelper = join(home, ".codex", "plugins", "market", "skills", "helper");
write(join(claudeCaveman, "SKILL.md"), SKILL_V1);
write(join(claudeCaveman, "notes.md"), "notes v1\n");
write(join(home, ".claude", "skills", "ultracave", "SKILL.md"), "local ultracave\n");
write(join(home, ".claude", "skills", "cloned", "SKILL.md"), "---\nname: cloned\ndescription: Reviews a pull request.\n---\n");
write(join(home, ".claude", "skills", "cloned", ".git", "HEAD"), "ref: refs/heads/main\n");
write(join(codexCaveman, "SKILL.md"), SKILL_V1);
const notes = join(home, ".claude", "skills", "notes");
write(join(pluginHelper, "SKILL.md"), "plugin helper\n");
const twins = ["one", "two"].map((plugin) => join(home, ".codex", "plugins", plugin, "skills", "twin"));
for (const [index, twin] of twins.entries()) write(join(twin, "SKILL.md"), `twin ${index + 1}\n`);
if (process.platform !== "win32") {
  write(join(root, "dotfiles", "linked", "SKILL.md"), "linked\n");
  symlinkSync(join(root, "dotfiles", "linked"), join(home, ".claude", "skills", "linked"));
}

// 가짜 GitHub: 주소 → 답. main 의 `net.fetch` 가 이 표만 본다.
const API = "https://api.github.com/repos/sample/skills";
const RAW = "https://raw.githubusercontent.com/sample/skills";
const blobSha = (text) => createHash("sha1").update(`blob ${Buffer.byteLength(text)}\0`).update(text).digest("hex");
const responses = {};
const addCommit = (commit, files) => {
  const tree = Object.entries(files).map(([path, text]) => ({ path, mode: path.endsWith(".sh") ? "100755" : "100644", type: "blob", sha: blobSha(text), size: Buffer.byteLength(text) }));
  responses[`${API}/git/trees/${commit}?recursive=1`] = JSON.stringify({ tree, truncated: false });
  for (const [path, text] of Object.entries(files)) responses[`${RAW}/${commit}/${path}`] = text;
};
const V1 = "1".repeat(40);
const V2 = "2".repeat(40);
const NOTES = "---\nname: notes\n---\nTake notes.\n";
const SIBLINGS = { "README.md": "root readme\n", "skills/notes/SKILL.md": NOTES, "skills/ultracave/SKILL.md": "remote ultracave\n", "skills/megacave/SKILL.md": "remote megacave\n" };
addCommit(V1, { ...SIBLINGS, "skills/caveman/SKILL.md": SKILL_V1, "skills/caveman/notes.md": "notes v1\n" });
addCommit(V2, { ...SIBLINGS, "skills/caveman/SKILL.md": SKILL_V2, "skills/caveman/scripts/run.sh": "#!/bin/sh\necho hi\n" });
write(join(notes, "SKILL.md"), NOTES);
responses[API] = JSON.stringify({ default_branch: "main" });
const HEAD = `${API}/commits/heads/main`;
responses[HEAD] = V1;

const skillsRequests = [];
const endpoint = fake.uniqueTestEndpoint();
const gateway = await fake.startFakeGateway(endpoint, [fake.APPROVAL_THREAD_LIST_RECORDING, fake.INTERRUPTED_TURN_RECORDING], {
  skills: (params) => {
    skillsRequests.push(params);
    const skill = (name, path, pluginId) => ({ name, description: "", path: join(path, "SKILL.md"), scope: "user", enabled: true, pluginId });
    return { data: [{ cwd: home, skills: [skill("caveman", codexCaveman, null), skill("helper", pluginHelper, "helper@market"), ...twins.map((twin, index) => skill("twin", twin, `twin${index}@market`))], errors: [] }] };
  },
});
const env = { ...process.env, HOME: home, USERPROFILE: home, AKRA_GATEWAY_ENDPOINT: endpoint, AKRA_DESKTOP_HIDDEN: "1", AKRA_DESKTOP_USER_DATA: join(root, "userData") };
delete env.ELECTRON_RUN_AS_NODE;

const failures = [];
const check = (name, ok) => {
  console.log(`${ok ? "PASS" : "FAIL"} ${name}`);
  if (!ok) failures.push(name);
};
const installed = (directory) => Object.fromEntries(readdirSync(directory, { recursive: true, withFileTypes: true }).filter((entry) => entry.isFile()).map((entry) => [join(entry.parentPath, entry.name).slice(directory.length + 1).replaceAll("\\", "/"), readFileSync(join(entry.parentPath, entry.name), "utf8")]));
const same = (left, right) => JSON.stringify(Object.entries(left).sort()) === JSON.stringify(Object.entries(right).sort());

const app = await electron.launch({ executablePath: electronPath, args: [desktopDir, ...(process.env.CI ? ["--no-sandbox"] : [])], env });
try {
  await app.evaluate(({ net, dialog }, table) => {
    globalThis.skillFixture = { responses: table, requests: [], confirms: [] };
    net.fetch = async (input) => {
      const url = String(input);
      globalThis.skillFixture.requests.push(url);
      await globalThis.skillFixture.hold;
      const body = globalThis.skillFixture.responses[url];
      return body === undefined ? new Response("", { status: 404 }) : new Response(body, { status: 200 });
    };
    dialog.showMessageBox = async (...args) => {
      globalThis.skillFixture.confirms.push(args.at(-1).message);
      return { response: 0 };
    };
  }, responses);
  const page = await app.firstWindow();
  // 다른 diff 에서 "긴 줄 바꾸기" 를 켠 상태이다.
  await page.evaluate(() => window.localStorage.setItem("akra.diffLongLines", "wrap"));
  await page.reload();
  await page.getByTestId("connection-phase").filter({ hasText: "연결됨" }).waitFor({ timeout: 30_000 });
  await clickTool(page, "skills-toggle");
  await page.getByTestId("skills-panel").waitFor({ timeout: 10_000 });
  const line = (name) => page.locator(`[data-testid="skill-row"][data-skill="${name}"]`);
  const row = (id) => page.locator(`[data-testid="skill-install"][data-skill="${id}"]`);
  const status = (id) => row(id).getByTestId("skill-status").innerText();
  const openSkill = async (name) => {
    if (await page.getByTestId("skill-page").count()) await page.getByTestId("skill-back").click();
    await page.getByTestId(`skill-open-${name}`).click();
    await page.getByTestId("skill-page").waitFor({ timeout: 10_000 });
  };
  await line("mine:caveman").waitFor({ timeout: 10_000 });

  // 찾는다.
  const search = page.getByTestId("skills-search");
  const names = () => page.getByTestId("skill-row").evaluateAll((rows) => rows.map((element) => element.dataset.skill));
  const all = (await names()).length;
  check("one line holds the same skill of two runtimes", (await line("mine:caveman").count()) === 1 && (await line("mine:caveman").innerText()).includes("Codex · Claude Code"));
  await search.fill("PULL review");
  check("the search finds a description", (await names()).join() === "mine:cloned");
  await search.fill("no such skill");
  check("the search says that nothing was found", (await page.getByTestId("skills-none").count()) === 1 && (await names()).length === 0);
  await search.press("Escape");
  check("Escape clears the search and keeps the panel", (await names()).length === all && (await search.inputValue()) === "");
  await page.getByTestId("skills-place-given").click();
  check("a place shows only its skills", (await names())[0] === "given:helper" && (await names()).length === 3);
  await page.getByTestId("skills-place-all").click();

  // 대화에 넣는다. 쓰던 글은 남고, 보내지 않는다.
  const composer = page.getByTestId("composer-input");
  await page.getByTestId("thread-entry").first().click();
  await composer.waitFor({ timeout: 10_000 });
  await composer.fill("fix this");
  check("two contents are different, so the button names the Codex copy", (await line("mine:caveman").getByTestId("skill-use").innerText()) === "Codex 의 것 넣기");
  await line("mine:caveman").getByTestId("skill-use").click();
  check("inserting keeps the draft and does not send it", (await composer.inputValue()) === "fix this $caveman ");
  // 한 도구에 같은 이름이 둘이면 줄도 둘이고, 고른 것의 경로를 넣는다.
  const second = page.getByTestId("skill-row").filter({ hasText: twins[1] });
  await composer.fill("");
  await second.getByTestId("skill-use").click();
  check("the second skill with the same name can be inserted by its path", (await composer.inputValue()) === `[$twin](${join(twins[1], "SKILL.md")}) `);
  await second.getByTestId("skill-open-twin").click();
  await page.getByTestId("skill-text").filter({ hasText: "twin 2" }).waitFor({ timeout: 10_000 });
  check("and it can be read", true);
  await page.getByTestId("skill-back").click();
  check("a skill that only Claude Code has offers no insert button", (await line("mine:notes").getByTestId("skill-use").count()) === 0);
  await composer.fill("");

  // 읽는다.
  await openSkill("notes");
  await page.getByTestId("skill-text").filter({ hasText: "Take notes." }).waitFor({ timeout: 10_000 });
  check("the page shows the text without the head", !(await page.getByTestId("skill-text").innerText()).includes("name: notes"));
  check("the page says why the skill cannot be inserted", (await page.getByTestId("skill-block").innerText()).includes("Claude Code 에만") && (await page.getByTestId("skill-page").getByTestId("skill-use").count()) === 0);
  await page.keyboard.press("Escape");
  check("Escape closes the page and gives the focus back to its line", (await page.getByTestId("skill-page").count()) === 0 && (await page.evaluate(() => document.activeElement?.dataset.testid)) === "skill-open-notes");
  await openSkill("caveman");
  check("the page says that the two copies are different", (await page.getByTestId("skill-differs").count()) === 1);
  check("a copy without a source offers only 출처 연결", (await row("claude:user:caveman").getByRole("button").allInnerTexts()).join("|") === "출처 연결" && (await status("claude:user:caveman")) === "출처 미확인");
  await openSkill("cloned");
  check("a skill that is a git repository is read-only", (await status("claude:user:cloned")) === "읽기 전용" && (await row("claude:user:cloned").innerText()).includes("git 으로 업데이트") && (await row("claude:user:cloned").getByRole("button").count()) === 0);
  check("the page shows the full path", (await row("claude:user:cloned").locator(".skill-path").innerText()) === join(home, ".claude", "skills", "cloned"));
  await openSkill("helper");
  check("a plugin install is read-only and has no buttons", (await status("codex:user:helper")) === "읽기 전용" && (await row("codex:user:helper").getByRole("button").count()) === 0);
  await page.getByTestId("skill-text").filter({ hasText: "plugin helper" }).waitFor({ timeout: 10_000 });
  if (process.platform !== "win32") {
    await openSkill("linked");
    await page.getByTestId("skill-unread").filter({ hasText: "링크" }).waitFor({ timeout: 10_000 });
    check("a linked skill folder is read-only and is not read", (await status("claude:user:linked")) === "읽기 전용" && (await row("claude:user:linked").getByRole("button").count()) === 0);
  }
  check("listing and reading do not use the network", (await app.evaluate(() => globalThis.skillFixture.requests.length)) === 0);
  await openSkill("caveman");

  // 출처를 연결한다. 원본의 묶음이 설치 파일과 같으므로 그 커밋을 설치 커밋으로 적는다.
  const caveman = row("claude:user:caveman");
  await caveman.getByTestId("skill-link").click();
  await caveman.getByTestId("skill-link-repository").fill("https://github.com/Sample/Skills");
  await caveman.getByTestId("skill-link-subpath").fill("skills/caveman");
  await caveman.getByTestId("skill-link-policy").selectOption("branch");
  await caveman.getByTestId("skill-link-ref").fill("main");
  await caveman.getByTestId("skill-link-submit").click();
  await caveman.getByTestId("skill-status").filter({ hasText: "최신 (브랜치 main)" }).waitFor({ timeout: 10_000 });
  check("linking a matching source records the installed commit", (await caveman.getByTestId("skill-source").innerText()).includes("sample/skills/skills/caveman · 브랜치 main · 설치 커밋 111111111111 (파일 묶음 일치)"));
  check("the other caveman copy stays without a source", (await status("codex:user:caveman")) === "출처 미확인");

  // 한 스킬의 확인이 도는 동안 다른 스킬에서 폼을 열고 쓴다. 두 행의 버튼과 폼은 서로 건드리지 않는다.
  const codexRow = row("codex:user:caveman");
  await app.evaluate(() => {
    globalThis.skillFixture.hold = new Promise((resolve) => {
      globalThis.skillFixture.release = resolve;
    });
  });
  await caveman.getByTestId("skill-check").click();
  await caveman.getByTestId("skill-check").filter({ hasText: "확인 중…" }).waitFor({ timeout: 10_000 });
  await codexRow.getByTestId("skill-link").click();
  await codexRow.getByTestId("skill-link-repository").fill("not a repository");
  await codexRow.getByTestId("skill-link-submit").click();
  await codexRow.getByTestId("skill-message").waitFor({ timeout: 10_000 });
  check("an action that ends on one skill keeps the buttons of a running skill disabled", await caveman.getByTestId("skill-check").isDisabled());
  await app.evaluate(() => globalThis.skillFixture.release());
  await caveman.getByTestId("skill-check").filter({ hasText: "지금 확인" }).waitFor({ timeout: 10_000 });
  const typed = codexRow.getByTestId("skill-link-repository");
  check("a check that ends on one skill keeps the open form of another skill", (await typed.count()) === 1 && (await typed.inputValue()) === "not a repository");
  await codexRow.getByTestId("skill-link-form").getByRole("button", { name: "닫기" }).click({ timeout: 5_000 });

  // 원본의 caveman 이 바뀌었다.
  await app.evaluate((_electron, [url, commit]) => {
    globalThis.skillFixture.responses[url] = commit;
  }, [HEAD, V2]);
  await caveman.getByTestId("skill-check").click();
  await caveman.getByTestId("skill-status").filter({ hasText: "업데이트 가능" }).waitFor({ timeout: 10_000 });
  check("a check does not change files", same(installed(claudeCaveman), { "SKILL.md": SKILL_V1, "notes.md": "notes v1\n" }));

  await caveman.getByTestId("skill-preview-open").click();
  await caveman.getByTestId("skill-preview").waitFor({ timeout: 10_000 });
  const previewFiles = (await caveman.getByTestId("skill-preview-file").locator("summary").allInnerTexts()).map((text) => text.replace(/\s+/g, " ").trim());
  check(`the preview lists per-file changes of this skill only (${previewFiles.join(" | ")})`, previewFiles.join("|") === "수정 SKILL.md 동작 변경 가능|삭제 notes.md|추가 scripts/run.sh 동작 변경 가능");
  await caveman.getByTestId("skill-diff").first().getByText("caveman v2").first().waitFor({ timeout: 15_000 });
  check("the preview opens the first file", true);
  check("long lines wrap as in every other diff", (await caveman.getByTestId("skill-diff").first().locator("[data-overflow]").first().getAttribute("data-overflow")) === "wrap");
  console.log("--- skill row text (preview open) ---");
  console.log(await caveman.innerText());
  console.log("----------------------------");

  await caveman.getByTestId("skill-apply").click();
  await caveman.getByTestId("skill-reload-note").waitFor({ timeout: 10_000 });
  await caveman.getByTestId("skill-status").filter({ hasText: "최신 (브랜치 main)" }).waitFor({ timeout: 10_000 });
  check("apply replaces the install with exactly the approved bundle", same(installed(claudeCaveman), { "SKILL.md": SKILL_V2, "scripts/run.sh": "#!/bin/sh\necho hi\n" }));
  check("main asked the user before it wrote", (await app.evaluate(() => globalThis.skillFixture.confirms)).join("|") === "이 스킬을 승인한 커밋의 파일로 바꿉니까?");
  check("sibling skills did not follow", same(installed(join(home, ".claude", "skills", "ultracave")), { "SKILL.md": "local ultracave\n" }) && readdirSync(join(home, ".claude", "skills")).sort().join("|") === (process.platform === "win32" ? "caveman|cloned|notes|ultracave" : "caveman|cloned|linked|notes|ultracave"));
  check("the same-name Codex copy is untouched", same(installed(codexCaveman), { "SKILL.md": SKILL_V1 }));
  check("the list is read again with forceReload after the apply", skillsRequests.at(-1)?.forceReload === true);

  await caveman.getByTestId("skill-rollback").click();
  await caveman.getByTestId("skill-status").filter({ hasText: "업데이트 가능" }).waitFor({ timeout: 10_000 });
  check("rollback restores the previous files and the ledger state", same(installed(claudeCaveman), { "SKILL.md": SKILL_V1, "notes.md": "notes v1\n" }) && (await caveman.getByTestId("skill-source").innerText()).includes("설치 커밋 111111111111"));

  // 저장소 하나로 나머지를 연결한다. 파일이 같은 것만 미리 고른다.
  await page.getByTestId("skill-back").click();
  check("the list tells how many skills have an update, whatever the search is", await (async () => {
    await search.fill("no such skill");
    const text = await page.getByTestId("skills-updates").innerText();
    await search.fill("");
    return text.includes("1개");
  })());
  await page.getByTestId("skills-menu").click();
  await page.getByTestId("skills-link-repository").click();
  await page.getByTestId("skill-repository").fill("https://github.com/Sample/Skills");
  await page.getByTestId("skill-find").click();
  await page.getByTestId("skill-found").waitFor({ timeout: 10_000 });
  const picks = await page.getByTestId("skill-pick").evaluateAll((boxes) => boxes.map((box) => `${box.dataset.match}:${box.checked}`).sort());
  check(`only a skill with the same files is chosen (${picks.join(" ")})`, picks.join() === "name:false,name:false,same:true");
  await page.getByTestId("skill-link-many").click();
  await page.getByTestId("skills-notice").filter({ hasText: "스킬 1개의 출처를 연결했습니다" }).waitFor({ timeout: 10_000 });
  await openSkill("notes");
  await page.getByTestId("skill-status").filter({ hasText: "최신 (브랜치 main)" }).waitFor({ timeout: 10_000 });
  check("linking many keeps the files, and leaves out what was not chosen", same(installed(notes), { "SKILL.md": NOTES }) && same(installed(codexCaveman), { "SKILL.md": SKILL_V1 }));
  await openSkill("ultracave");
  check("a skill with only the same name has no source yet", (await status("claude:user:ultracave")) === "출처 미확인");

  // 모두 확인한다. 하나가 실패해도 나머지를 확인하고, 실패를 최신이라고 하지 않는다.
  await page.getByTestId("skill-back").click();
  await app.evaluate((_electron, url) => { delete globalThis.skillFixture.responses[url]; }, HEAD);
  await page.getByTestId("skills-menu").click();
  await page.getByTestId("skills-check-all").click();
  await page.getByTestId("skills-notice").filter({ hasText: "2개는 확인하지 못했습니다" }).waitFor({ timeout: 10_000 });
  check("a failed check is not shown as latest", (await line("mine:notes").innerText()).includes("확인 실패") && (await page.getByTestId("skills-updates").count()) === 0);

  const requests = await app.evaluate(() => globalThis.skillFixture.requests);
  check("only public GitHub read addresses of the linked repository were requested", requests.length > 0 && requests.every((url) => url === API || url.startsWith(`${API}/`) || url.startsWith(`${RAW}/`)));
  check("only files of linked skills were downloaded", requests.every((url) => !url.startsWith(RAW) || url.includes("/skills/caveman/") || url.includes("/skills/notes/")));
  check("the panel never starts a turn", !gateway.receivedMethods.includes("turn/start") && !gateway.receivedMethods.includes("turn/steer"));
} catch (error) {
  check(`flow finished without error (${String(error).split("\n")[0]})`, false);
} finally {
  // 창을 닫으면 앱이 끝난다. app.close() 는 쓰지 않는다 (P2 기록 참고).
  const exited = new Promise((resolve) => app.process().once("exit", resolve));
  for (const window of app.windows()) await window.close();
  await Promise.race([exited, new Promise((resolve) => setTimeout(resolve, 10_000))]);
  await gateway.close();
  rmSync(root, { recursive: true, force: true });
}
process.exit(failures.length === 0 ? 0 : 1);
