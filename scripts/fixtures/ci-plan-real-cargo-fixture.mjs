import { copyFileSync, mkdirSync, readFileSync, unlinkSync } from "node:fs";
import { dirname, join } from "node:path";
import { writeFixtureFile } from "./ci-plan-fixture.mjs";

export const PRODUCTION_SOURCES = [
  "rust-toolchain.toml",
  "scripts/agent-plan.mjs", "scripts/ci-impact-plan.mjs", "scripts/ci-plan-inputs.mjs", "scripts/is-main.mjs",
  "scripts/ci-process-progress.mjs", "scripts/ci-performance.mjs", "scripts/ci-scope.mjs",
  "scripts/check_crate_boundaries.mjs", "scripts/run_native_rust_contracts.mjs",
  "scripts/ci-contract-targets.mjs", "scripts/ci-workflow-plan.mjs",
  "scripts/check_native_pr.ps1", "scripts/check_native_pr.sh", "scripts/check_windows_portable.sh",
];
const fence = "/// " + String.fromCharCode(96).repeat(3);
const leafSource = [
  '#[path = "rename me.rs"]', "mod renamed;", "mod committed;", "mod staged;", "mod unstaged;", "mod deleted;", "",
  "/// Returns the fixture value.", "///", fence, "/// assert_eq!(leaf::value(), 1);", fence,
  "pub fn value() -> u32 {", "    renamed::value() + committed::value() + staged::value() + unstaged::value() + deleted::value()", "}", "",
  "#[cfg(test)]", "mod tests {",
  "    #[test]", "    fn contract_case() { assert_eq!(super::value(), 1); }",
  "    #[test]", "    fn remainder_case() { assert_eq!(super::value(), 1); }",
  '    #[cfg(feature = "extra")]', "    #[test]", "    fn all_feature_only() { assert_eq!(super::value(), 1); }",
  "    #[test]", "    #[ignore]", '    fn ignored_sentinel() { panic!("ignored fixture must never run"); }', "}", "",
].join("\n");
const ordinaryLibrary = name => [
  "/// Returns one.", "///", fence, "/// assert_eq!(" + name + "::value(), 1);", fence,
  "pub fn value() -> u32 { 1 }", "",
  "#[cfg(test)]", "mod tests {", "    #[test]", "    fn ordinary_case() { assert_eq!(super::value(), 1); }", "}", "",
].join("\n");

export async function createRealCargoFixture({ directory, sourceRoot, env, invoke, contracts = false }) {
  mkdirSync(directory, { recursive: true });
  for (const path of PRODUCTION_SOURCES) {
    const target = join(directory, path);
    mkdirSync(dirname(target), { recursive: true });
    copyFileSync(join(sourceRoot, path), target);
  }
  const write = (path, content) => writeFixtureFile(directory, path, content);
  const hooks = join(directory, ".git", "acceptance-empty-hooks");
  const git = async args => (await invoke("git", ["--no-optional-locks", "-C", directory,
    "-c", "core.hooksPath=" + hooks, "-c", "core.fsmonitor=false",
    "-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false", ...args],
  { cwd: directory, env, label: "fixture-git" })).stdout.trim();
  write(".gitignore", "target/\nartifacts/\n");
  write("Cargo.toml", [
    "[package]", 'name = "akra-ade"', 'version = "0.1.0"', 'edition = "2024"', "",
    "[workspace]", 'members = ["crates/leaf", "crates/other"]', 'resolver = "3"', "",
  ].join("\n"));
  const ownership = {
    schemaVersion: 1, revision: 1, rootPackage: "akra-ade",
    fullInputs: ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "scripts/"],
    contracts: contracts ? [{
      id: "leaf-contract", owner: "leaf", target: { kind: "lib", name: "leaf" },
      filter: "tests::contract_case", platforms: ["linux", "macos", "windows"],
      features: "default-and-all", isolation: "process-per-filter",
    }] : [],
    packages: [
      { name: "akra-ade", manifest: "Cargo.toml", sourcePrefixes: ["src/"] },
      { name: "leaf", manifest: "crates/leaf/Cargo.toml", sourcePrefixes: ["crates/leaf/"] },
      { name: "other", manifest: "crates/other/Cargo.toml", sourcePrefixes: ["crates/other/"] },
    ].map(entry => ({ state: "active", consumerCoverage: "full", workspaceDependencies: [], externalInputs: [], ...entry })),
  };
  write("scripts/ci-crate-ownership.json", JSON.stringify(ownership, null, 2) + "\n");
  write("src/lib.rs", ordinaryLibrary("akra_ade"));
  for (const name of ["leaf", "other"]) {
    write("crates/" + name + "/Cargo.toml", [
      "[package]", 'name = "' + name + '"', 'version = "0.1.0"', 'edition = "2024"', "",
      "[features]", "default = []", "extra = []", "",
    ].join("\n"));
  }
  write("crates/other/src/lib.rs", ordinaryLibrary("other"));
  write("crates/leaf/src/lib.rs", leafSource);
  for (const name of ["committed", "staged", "unstaged", "deleted"]) {
    write("crates/leaf/src/" + name + ".rs", "pub fn value() -> u32 { 0 }\n");
  }
  write("crates/leaf/src/rename me.rs", "pub fn value() -> u32 { 1 }\n");
  write("crates/leaf/src/main.rs", [
    "fn main() { assert_eq!(leaf::value(), 1); }", "",
    "#[cfg(test)]", "mod tests {", "    #[test]", "    fn binary_case() { assert_eq!(leaf::value(), 1); }", "}", "",
  ].join("\n"));
  write("crates/leaf/tests/integration.rs", "#[test]\nfn integration_case() { assert_eq!(leaf::value(), 1); }\n");
  await invoke("cargo", ["generate-lockfile", "--offline"], { cwd: directory, env, label: "fixture-lock" });
  await invoke("cargo", ["fmt", "--all"], { cwd: directory, env, label: "fixture-format" });
  await git(["init", "-q", "--template="]);
  mkdirSync(hooks, { recursive: true });
  for (const [key, value] of [
    ["core.hooksPath", hooks], ["core.fsmonitor", "false"],
    ["commit.gpgsign", "false"], ["tag.gpgsign", "false"],
  ]) await git(["config", "--local", key, value]);
  await git(["config", "--local", "user.name", "Local Cargo acceptance"]);
  await git(["config", "--local", "user.email", "ci-fixture@example.invalid"]);
  await git(["config", "--local", "core.autocrlf", "false"]);
  await git(["add", "."]);
  await git(["commit", "-qm", "real Cargo acceptance baseline"]);
  const prerelease = await git(["rev-parse", "HEAD"]);
  await git(["update-ref", "refs/remotes/origin/prerelease", prerelease]);
  write("crates/other/src/lib.rs", readFileSync(join(directory, "crates/other/src/lib.rs"), "utf8") + "// other change before dev\n");
  await git(["add", "."]);
  await git(["commit", "-qm", "other change already on dev"]);
  const dev = await git(["rev-parse", "HEAD"]);
  await git(["update-ref", "refs/remotes/origin/dev", dev]);
  write("crates/leaf/src/committed.rs", readFileSync(join(directory, "crates/leaf/src/committed.rs"), "utf8") + "// committed leaf change\n");
  await git(["add", "."]);
  await git(["commit", "-qm", "leaf change after dev"]);
  return { directory, env, git, write, ownership, prerelease, dev, head: await git(["rev-parse", "HEAD"]),
    tree: await git(["rev-parse", "HEAD^{tree}"]) };
}

export async function addDirtyCargoInputs(fixture) {
  const { directory, write, git } = fixture;
  for (const name of ["staged", "unstaged"]) {
    const path = "crates/leaf/src/" + name + ".rs";
    write(path, readFileSync(join(directory, path), "utf8") + "// " + name + " leaf change\n");
    if (name === "staged") await git(["add", path]);
  }
  await git(["mv", "crates/leaf/src/rename me.rs", "crates/leaf/src/이름 changed.rs"]);
  unlinkSync(join(directory, "crates/leaf/src/deleted.rs"));
  write("crates/leaf/src/untracked 한글.rs", "pub fn value() -> u32 { 0 }\n");
  const library = readFileSync(join(directory, "crates/leaf/src/lib.rs"), "utf8")
    .replace('"rename me.rs"', '"이름 changed.rs"')
    .replace("mod deleted;", '#[path = "untracked 한글.rs"]\nmod untracked;')
    .replace("deleted::value()", "untracked::value()");
  write("crates/leaf/src/lib.rs", library);
}

export function introduceFailingTest(fixture) {
  const path = "crates/leaf/src/lib.rs";
  const source = readFileSync(join(fixture.directory, path), "utf8");
  const from = "fn contract_case() {\n        assert_eq!(super::value(), 1);";
  if (!source.includes(from)) throw new Error("Expected formatted fixture test is absent.");
  fixture.write(path, source.replace(from, "fn contract_case() {\n        assert_eq!(super::value(), 2);"));
}
