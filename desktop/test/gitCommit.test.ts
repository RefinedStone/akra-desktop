// 변경 패널의 모두 스테이지와 커밋이다. 임시 폴더의 진짜 git 저장소로 시험한다.
import { execFileSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { commitStaged, stageAll } from "../src/main/gitCommit";
import { FILTER_MESSAGE, planGitFileAction, readGitStatus, executeGitFilePlan } from "../src/main/gitStatus";

describe("stage all and commit", () => {
  let root = "";
  const git = (...args: string[]) => execFileSync("git", args, { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
  const write = (path: string, text: string) => writeFileSync(join(root, path), text);
  const shown = async () => { const status = await readGitStatus(root); return status.ok ? status.stagedId : undefined; };
  const staged = () => git("diff", "--cached", "--name-only", "--no-renames").trim().split("\n").filter(Boolean);

  beforeEach(() => {
    root = mkdtempSync(join(tmpdir(), "akra-commit-"));
    git("init", "-q", "-b", "main");
    for (const [key, value] of [["user.name", "Tester"], ["user.email", "t@example.invalid"], ["commit.gpgsign", "false"], ["core.autocrlf", "false"], ["core.hooksPath", ".git/hooks"]]) git("config", key!, value!);
    write("a.txt", "one\n");
    write("old name.txt", "a long enough line to find the rename\n");
    git("add", ".");
    git("commit", "-q", "-m", "first");
  });
  afterEach(() => {
    vi.unstubAllEnvs();
    rmSync(root, { recursive: true, force: true, maxRetries: 5 });
  });

  it("stages every listed change from a subfolder, leaves out a very large new folder, and takes it back", async () => {
    write("a.txt", "two\n");
    renameSync(join(root, "old name.txt"), join(root, "[new] 이름.txt"));
    mkdirSync(join(root, "src/deep"), { recursive: true });
    write("src/deep/b.txt", "b\n");
    mkdirSync(join(root, "cache"));
    for (let index = 0; index < 201; index += 1) write(`cache/${index}`, "");

    expect(await stageAll(join(root, "src"), true)).toEqual({ ok: true, skipped: ["cache/"] });
    expect(staged().sort()).toHaveLength(4);
    expect(git("status", "--porcelain", "-uno").includes(" D")).toBe(false);
    expect(await stageAll(root, true)).toMatchObject({ ok: false, message: expect.stringContaining("cache/") });

    expect(await stageAll(root, false)).toEqual({ ok: true, skipped: [] });
    expect(staged()).toEqual([]);
    expect(git("show", ":a.txt")).toBe("one\n");
  });

  it("commits only what the screen showed as staged and keeps the message as written", async () => {
    write("a.txt", "two\n");
    write("later.txt", "later\n");
    git("add", "a.txt");
    const message = "feat: 두 번째\n\n#12 를 고친다\n- 항목";
    const before = await shown();
    // 같은 경로에 다른 내용을 스테이지했거나 브랜치를 바꿨으면 화면이 보여 준 것이 아니다.
    write("a.txt", "three\n");
    git("add", "a.txt");
    expect(await commitStaged(root, message, before)).toMatchObject({ ok: false, message: expect.stringContaining("화면과 다릅니다") });
    const again = await shown();
    git("checkout", "-q", "-b", "elsewhere");
    expect(await commitStaged(root, message, again)).toMatchObject({ ok: false, message: expect.stringContaining("화면과 다릅니다") });
    const done = await commitStaged(root, `${message}\n\n`, await shown());
    expect(done).toEqual({ ok: true, shortSha: git("rev-parse", "--short", "HEAD").trim() });
    expect(git("log", "-1", "--format=%B").trim()).toBe(message);
    expect(git("show", "--format=", "--name-only", "HEAD").trim()).toBe("a.txt");
    const status = await readGitStatus(root);
    expect(status.ok && status.files.map((file) => file.path)).toEqual(["later.txt"]);
    // 화면이 본 뒤에 다른 커밋이 있었어도 까닭은 지금의 HEAD 의 것이다.
    const headOid = git("rev-parse", "HEAD").trim();
    expect(status).toMatchObject({ headOid });
    expect(await commitStaged(root, "nothing", again)).toEqual({ ok: false, message: "스테이지한 변경이 없습니다.", headOid });
  });

  it("notices what is staged outside the subfolder even when git shows paths relative to it", async () => {
    git("config", "diff.relative", "true");
    mkdirSync(join(root, "src"));
    write("src/b.txt", "b\n");
    git("add", "src/b.txt");
    const seen = await readGitStatus(join(root, "src"));
    write("a.txt", "two\n");
    git("add", "a.txt");
    expect(await commitStaged(join(root, "src"), "x", seen.ok && seen.stagedId)).toMatchObject({ ok: false, message: expect.stringContaining("화면과 다릅니다") });
    const status = await readGitStatus(join(root, "src"));
    expect(status.ok && status.files.map(({ path, added }) => [path, added])).toEqual([["a.txt", 1], ["src/b.txt", 1]]);
  });

  it("notices a staged submodule that the settings of git leave out", async () => {
    git("config", "diff.ignoreSubmodules", "all");
    write("a.txt", "two\n");
    git("add", "a.txt");
    const seen = await shown();
    git("update-index", "--add", "--cacheinfo", `160000,${git("rev-parse", "HEAD").trim()},module`);
    expect(await commitStaged(root, "x", seen)).toMatchObject({ ok: false, message: expect.stringContaining("화면과 다릅니다") });
  });

  it("takes back what is staged before the first commit, also when the file changed again", async () => {
    git("checkout", "-q", "--orphan", "fresh");
    expect(await commitStaged(root, "x", "before the branch")).toMatchObject({ ok: false, headOid: null });
    for (const all of [true, false]) {
      git("add", ".");
      write("a.txt", `changed again ${all}\n`);
      const one = all ? null : await planGitFileAction(root, "unstage", "a.txt");
      expect(one ? one.ok && await executeGitFilePlan(one.plan) : await stageAll(root, false)).toMatchObject({ ok: true });
      expect(git("ls-files").split("\n")).not.toContain("a.txt");
      expect(readFileSync(join(root, "a.txt"), "utf8")).toBe(`changed again ${all}\n`);
    }
  });

  it("stages only the removal of a file that a folder replaced", async () => {
    write(".gitattributes", "*.bin filter=lfs\n");
    git("add", ".");
    git("commit", "-q", "-m", "attributes");
    rmSync(join(root, "a.txt"));
    mkdirSync(join(root, "a.txt"));
    write("a.txt/original.bin", "original\n");
    expect(await stageAll(root, true)).toEqual({ ok: true, skipped: [] });
    expect(staged()).toEqual(["a.txt"]);
    git("restore", "--staged", "a.txt");
    const one = await planGitFileAction(root, "stage", "a.txt");
    if (!one.ok) throw new Error(one.message);
    expect(await executeGitFilePlan(one.plan)).toMatchObject({ ok: true });
    expect(staged()).toEqual(["a.txt"]);
  });

  it("runs the hook of the repository and returns what it said", async () => {
    write(".git/hooks/pre-commit", "#!/bin/sh\necho 'lint: a.txt:1 is wrong'\nexit 1\n");
    chmodSync(join(root, ".git/hooks/pre-commit"), 0o755);
    write("a.txt", "two\n");
    git("add", "a.txt");
    expect(await commitStaged(root, "blocked", await shown())).toEqual({ ok: false, message: "lint: a.txt:1 is wrong", headOid: git("rev-parse", "HEAD").trim() });
    expect(git("rev-list", "--count", "HEAD").trim()).toBe("1");
    expect(staged()).toEqual(["a.txt"]);
  });

  it("lets a hook stage a file through the filters of the user", async () => {
    // 이 PC 의 진짜 LFS 를 쓰지 않는다.
    vi.stubEnv("GIT_CONFIG_NOSYSTEM", "1");
    vi.stubEnv("GIT_CONFIG_GLOBAL", join(root, ".git/none"));
    git("config", "filter.lfs.clean", "sed s/original/pointer/");
    write(".gitattributes", "*.bin filter=lfs\n");
    write(".git/hooks/pre-commit", "#!/bin/sh\ngit add big.bin\n");
    chmodSync(join(root, ".git/hooks/pre-commit"), 0o755);
    write("big.bin", "original\n");
    write("a.txt", "two\n");
    git("add", "a.txt");
    expect(await commitStaged(root, "with a hook", await shown())).toMatchObject({ ok: true });
    expect(git("show", "HEAD:big.bin")).toBe("pointer\n");
  });

  it("refuses an empty message, a detached head, a conflict, and staging a file with a content filter", async () => {
    write("a.txt", "two\n");
    git("add", "a.txt");
    expect((await commitStaged(root, " \n", await shown())).ok).toBe(false);
    git("checkout", "-q", "--detach");
    expect(await commitStaged(root, "x", await shown())).toMatchObject({ ok: false, message: expect.stringContaining("브랜치가 없습니다") });
    git("checkout", "-q", "main");
    write(".gitattributes", "*.txt filter=lfs\n");
    write("a.txt", "three\n");
    expect(await stageAll(root, true)).toEqual({ ok: false, message: FILTER_MESSAGE, headOid: git("rev-parse", "HEAD").trim() });
    rmSync(join(root, ".gitattributes"));

    git("commit", "-q", "-a", "-m", "mine");
    git("checkout", "-q", "-b", "other", "HEAD~1");
    write("a.txt", "theirs\n");
    git("commit", "-q", "-a", "-m", "theirs");
    expect(() => git("merge", "main")).toThrow();
    for (const refused of [await stageAll(root, true), await stageAll(root, false), await commitStaged(root, "x", await shown())]) {
      expect(refused).toMatchObject({ ok: false, message: expect.stringContaining("충돌") });
    }
  });
});
