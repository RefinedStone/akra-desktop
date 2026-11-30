import { execFileSync } from "node:child_process";

/** Fixture Git must never inherit routing or executable configuration from the invoking shell. */
export function isolatedGitEnvironment(environment: NodeJS.ProcessEnv = process.env): NodeJS.ProcessEnv {
  return Object.fromEntries(Object.entries(environment).filter(([key]) => !key.toUpperCase().startsWith("GIT_")));
}

export function fixtureGit(cwd: string, args: readonly string[], environment: NodeJS.ProcessEnv = process.env): string {
  return execFileSync("git", args, {
    cwd,
    env: isolatedGitEnvironment(environment),
    windowsHide: true,
    encoding: "utf8",
  }).trim();
}
