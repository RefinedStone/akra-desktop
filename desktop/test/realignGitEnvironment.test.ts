import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { fixtureGit, isolatedGitEnvironment } from "./e2e/fixtures/isolatedGit";

describe("realign Git fixture isolation", () => {
  it("removes Git environment keys without depending on casing", () => {
    expect(isolatedGitEnvironment({
      PATH: "host-path", TEMP: "fixture-temp", GIT_DIR: "outside", git_work_tree: "outside",
      Git_Index_File: "outside-index", GIT_CONFIG_COUNT: "1", GIT_CONFIG_KEY_0: "core.hooksPath",
      GIT_CONFIG_VALUE_0: "outside-hooks",
    })).toEqual({ PATH: "host-path", TEMP: "fixture-temp" });
  });

  it("keeps the outside refs, index, config and files unchanged for fixture and bare-remote writes", () => {
    const root = mkdtempSync(join(tmpdir(), "akra-realign-git-env-"));
    const outside = join(root, "outside"), repository = join(root, "fixture"), remote = join(root, "remote.git");
    mkdirSync(outside);
    mkdirSync(repository);
    const git = (cwd: string, args: readonly string[], environment: NodeJS.ProcessEnv = process.env) =>
      fixtureGit(cwd, ["-c", "user.name=QA", "-c", "user.email=qa@example.invalid", ...args], environment);
    try {
      git(outside, ["init", "-qb", "main"]);
      writeFileSync(join(outside, "sentinel"), "outside repository");
      git(outside, ["add", "sentinel"]);
      git(outside, ["commit", "-qm", "outside baseline"]);
      const refs = git(outside, ["show-ref"]);
      const index = readFileSync(join(outside, ".git", "index"));
      const config = readFileSync(join(outside, ".git", "config"));
      const contaminated = {
        ...process.env,
        GIT_DIR: join(outside, ".git"),
        GIT_WORK_TREE: outside,
        GIT_INDEX_FILE: join(outside, ".git", "index"),
        GIT_CONFIG_COUNT: "1",
        GIT_CONFIG_KEY_0: "core.hooksPath",
        GIT_CONFIG_VALUE_0: join(outside, "inherited-hooks"),
      };
      git(repository, ["init", "-qb", "main"], contaminated);
      git(repository, ["config", "fixture.owner", "isolated"], contaminated);
      writeFileSync(join(repository, "fixture"), "first");
      git(repository, ["add", "fixture"], contaminated);
      git(repository, ["commit", "-qm", "fixture first"], contaminated);
      const first = git(repository, ["rev-parse", "HEAD"], contaminated);
      writeFileSync(join(repository, "fixture"), "second");
      git(repository, ["add", "fixture"], contaminated);
      git(repository, ["commit", "-qm", "fixture second"], contaminated);
      const second = git(repository, ["rev-parse", "HEAD"], contaminated);
      git(root, ["clone", "--bare", "--quiet", repository, remote], contaminated);
      fixtureGit(remote, ["update-ref", "refs/heads/main", first, second], contaminated);

      expect(git(remote, ["rev-parse", "refs/heads/main"])).toBe(first);
      expect(git(repository, ["rev-parse", "HEAD"])).toBe(second);
      expect(git(repository, ["config", "--local", "fixture.owner"])).toBe("isolated");
      expect(git(outside, ["show-ref"])).toBe(refs);
      expect(readFileSync(join(outside, ".git", "index"))).toEqual(index);
      expect(readFileSync(join(outside, ".git", "config"))).toEqual(config);
      expect(readFileSync(join(outside, "sentinel"), "utf8")).toBe("outside repository");
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});
