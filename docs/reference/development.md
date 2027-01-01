# Development and Delivery Guide

[한국어](../ko/reference/development.md)

This document consolidates the repository map, coding rules, tests, worktree coordination, and
GitHub delivery workflow. `AGENTS.md` remains the compact instruction entrypoint.

## Repository Map

- `src/core/`: headless app command/effect/completion/snapshot runtime
- `crates/domain/src/domain/`: pure conversation, session, planning, parallel, terminal, and review models
  (package `akra-domain`)
- `crates/platform/src/`: configuration, diagnostics, private files, local IPC, subprocesses, and the shared
  test helpers (package `akra-platform`)
- `crates/services/src/application/service/`: use-case orchestration and control-plane services (package
  `akra-services`)
- `src/application/service/`: only the service tests that need outbound adapters or composition
- `crates/ports/src/application/port/`: adapter-independent boundary contracts (package `akra-ports`)
- `crates/ports/src/application/port/inbound/`: adapter-facing use-case interfaces and request/response contracts
- `crates/ports/src/application/port/outbound/`: application-owned integration capability contracts
- `src/adapter/inbound/{cli,gateway,admin_api,telegram_bot}/`: operator adapters
- `desktop/`: Electron client of the Gateway
- `crates/outbound/src/adapter/outbound/{app_server,db,filesystem,git,github,telegram}/`: concrete boundaries (package `akra-outbound`)
- `src/adapter/outbound/`: only the outbound adapter tests that need services or composition
- `src/kernel/`: the running repository kernel (host thread, runtime, effects, event journal). `src/kernel/mod.rs`
  reexports the names that an inbound adapter may use
- `src/composition/`: production dependency wiring
- `schema/`: checked-in app-server protocol snapshot and provenance (rewrite it with
  `bash scripts/refresh_codex_app_server_schema.sh` after a Codex upgrade), and the exported Akra kernel spec
  `akra-kernel-spec.json` (rewrite it with `bash scripts/refresh_akra_kernel_spec.sh` after a kernel
  protocol change; a test fails when it is stale)
- `templates/admin/`, `assets/admin/`: Admin UI templates and packaged assets
- `npm/`: launcher, platform packages, and Node tests
- `scripts/`: validation, packaging, GitHub identity, planning, and cleanup helpers
- `tests/`: cross-layer integration and architecture gates
- `docs/`: current references, executable validation contracts, explicit future plans, evidence,
  and compact pinned competitor research

## Coding Rules

- Write explicit Rust that a Spring Boot/Kotlin developer can scan quickly.
- Use small single-purpose functions and consistent `Service`, `Port`, `Adapter`, `Request`,
  `Response`, and `State` names.
- Prefer straightforward structs and methods over macro-heavy or speculative abstractions.
- Keep mapping in adapters and pure decisions in domain code.
- Make inbound adapters depend on narrow inbound ports; implement those ports in services/use cases.
- Return `Result` at fallible boundaries; avoid `panic!` outside tests.
- Add an outbound port only when a real integration boundary exists.
- Keep composition wiring near entrypoints; feature code must not import convenient concrete leaves.
- Import symbols explicitly in app runtime/controller/presentation/planning modules; avoid parent
  wildcard imports.

Choose the owning layer before editing. Keep new context-facing modules near 600 LOC;
split mixed-responsibility files before they pass roughly 800 LOC.

## Commands and Tests

Local checks are a quick pre-flight. Small development PRs require `Dev Gate`; frozen prerelease
promotions require the full `CI Gate`. See [branch and CI strategy](ci-branch-strategy.md). Before each commit, run
`git diff --check`, and `cargo fmt --all` when Rust changed.

When Rust or Node source changed, first run the tests related to the change: the changed module, the
boundary checks when layers or public APIs move, and `node --test` for a changed script. Run the
deterministic change planner and executor (the full local gate) when the user asks for it; `Dev Gate`
checks every PR. The planner uses the shared base/head Cargo graph and ownership policy, includes staged, unstaged, untracked, renamed
and deleted inputs, and recollects their content identity immediately before execution. Unknown
inputs and root consumers retain the existing full gate. Skip it for docs, CI workflow, or
config-only changes: use the diff check, and let `CI Gate` prove the workflow.

```text
node scripts/agent-plan.mjs --explain
node scripts/agent-plan.mjs --run
```

`--json` emits a machine-readable plan without executing checks. Saved plans fix the source SHA,
local contents, base, graph, ownership and requested configuration; changing any of these requires
a fresh plan. Keep saved JSON under ignored `artifacts/` so the plan file does not become a new
validation input. See [local validation](ci-local-validation.md) for saved plans, PowerShell/POSIX
entrypoints, offline metadata, measurements and supported execution conditions.

Common commands are platform-neutral:

```text
cargo run --bin akra -- --help
cargo build
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
```

The complete Rust suite and npm release archive tests require a POSIX environment. Run the broad
POSIX/CI gate with:

```bash
. "$HOME/.cargo/env"
bash scripts/check_native_pr.sh
```

On Windows, use the native PowerShell gate instead of invoking the POSIX script through Git Bash or
WSL:

```powershell
powershell -File scripts/check_native_pr.ps1 -Mode Full
```

If `cargo` or `rg` is not on `PATH` (no `~/.cargo/bin` proxies), reinstall `rustup` to restore them.
As a stopgap for one session, prepend
`$env:USERPROFILE\.rustup\toolchains\<rust-toolchain channel>-x86_64-pc-windows-msvc\bin` and a
folder that contains `rg.exe`.

The Windows gate runs terminal CLI and headless boundary tests, Windows-safe Node/admin checks, rustfmt, clippy, and
the code-deterministic Windows security/process/worktree contracts. `-Mode Rust` and `-Mode Admin`
provide proportional local subsets. `-Mode Portable` is the clean-runner CI mode and additionally
checks host executable trust/ACL behavior, which can legitimately reject a developer machine's
mutable Node or package-manager install. The full `cargo test --locked` suite remains Ubuntu/CI-owned
because many subprocess and filesystem tests intentionally assume a POSIX host.

The kernel simulation test (`src/kernel/kernel_host/simulation.rs`) runs the real kernel host
with a fake clock, fake effect executor, and fake app-server, and checks kernel invariants for 24
seeds on every `cargo test`. Run more seeds with `AKRA_SIM_SEEDS=<count>`, and reproduce a reported
failure with `AKRA_SIM_SEED=<seed> cargo test --locked kernel_simulation`.

Tests run git through `crate::test_utils::git_command()` (or the one `git_command` helper of an
integration test file), never through a raw `Command::new("git")`. The helper drops every inherited
`GIT_*` variable. A test run started from a git hook or an agent shell can inherit `GIT_DIR`, and then
fixture `init`, `config user.*`, `commit`, and `reset` run in the real work repository; 123 commits
reached this repository with the fixture identity that way. An architecture test enforces the helper,
and `scripts/gh-akra.sh pr create` refuses commits, or a repository identity, on documentation
domains (`example.*`, `.example`, `.test`). The host-owned parallel worker identity
(`akra@localhost.invalid`) stays allowed.

Use unit tests beside modules and integration tests under `tests/`. Prioritize app-server parsing,
stream reduction, session mapping, planning authority mutations, and parallel recovery boundaries.
Primitive-sensitive terminal changes also follow
[the validation methodology](../validation/terminal-ui-testing-methodology.md) and attach the
required real-terminal evidence.

A unit test that reaches the planning store or a Gateway client needs `test_utils::install_test_runtime_roots()`.
The shared fixtures `test_utils::git_command()` and `test_utils::platform_safe_temp_dir()` already call it. Without
it the test fails with "the runtime roots are not set" and does not open the developer's own home.

### Desktop screen scenarios

A screen scenario ([plan 44](../plan/44-plan-screen-scenarios.md)) opens the real Desktop renderer
with fake kernel answers. It uses no Gateway, no main-process IPC, and no daemon. A scenario is
`desktop/scenarios/<plan>-<name>.ts` and exports `scenario` (type `Scenario`): stages that name the
expected text or `data-testid`, an `answer` function for JSON-RPC requests, and typed `bridge`
fixtures for calls that main would answer. A scenario can also set the starting UI state (`ui`: the
open side panel, whether it is maximized, and the chosen folder), and a stage can list `steps`: test ids that the page clicks
after the app starts (for example a list item that opens a detail) or scrolls into view. Every scenario starts from
`desktop/src/renderer/scenario/baseScenario.ts`, which also answers the kernel attach.

A plan's UI variants use a scenario folder `desktop/scenarios/<plan>-<name>/`: `core.ts` holds the
typed core values per stage and the `answer` built from them, `variants/*.tsx` holds the variant
components, and `scenario.ts` lists the stages and `variants`. A variant fills named slots in the
real app (`desktop/src/renderer/slots.ts`: `sidebar`, `top-bar`, `main`, `right-panel`,
`conversation-end`, `conversation-top`, `composer`, `top-tools`, `panel-tabs`,
`review-panel`, `goal-panel`, `settings`) and gets the
stage name and the existing screen of that slot (`children`), and `goTo(stage, play)` so its buttons
can move to another stage. With `play`, the page gets `play=1` and the variant may move on by itself
(for example while dot works); the band removes `play`. The product entry never fills the
slot table, so the product always draws the existing screen. A variant can set its own `steps` and
expectations per stage. The band switches variants (`?variant=<id>`); the first variant is the
default. See `desktop/scenarios/example-variants/`.

```text
cd desktop
npm run scenario -- <name>                    # Vite dev server in the default browser
npm run scenario:capture -- <name> [--variant <id>] [--dev]    # each stage (of each variant) in a hidden Electron window without a preload
```

The capture writes PNG files and `report.json` under `desktop/scenario-out/captures/<name>/`, outside the packaged `out/`. It fails
on a missing expectation, an expectation outside the captured area (for example below a scroll),
a console error, IPC from the window, or a blocked request, navigation, or
window. With variants it writes `<variant>/<stage>.png` and also fails when the visible text outside
the used slots differs between variants at the same stage.

New plan documents from plan 45 carry a `## 사용자 화면` section with `화면 없음: <reason>` or an
existing scenario path. A plan with a scenario is approved only with all of these
([plan 44 §5.7](../plan/44-plan-screen-scenarios.md#57-기획-문서-규칙과-승인-조건)): a `### 시안` table
whose first column is the variant id (two rows, or one row and `시안 하나: <reason>`), a
`고른 시안: <id>` line from that table (not `대기`), a `고른 근거:` line with the link to the PR
comment where a person picked the variant, a `### core 범위` table with at least one row, only the
picked variant's files in the scenario's `variants/`, and one screen
`docs/plan/screens/<plan>-<name>-<picked id>.png` of at most 200 KB.
`desktop/scripts/check-plan-screens.mjs` checks this. `Dev Gate` runs the base branch's copy of it on
the PR's files in every PR, so a plan PR cannot merge while its variant is not picked.

### npm audit exceptions

The Node checks run `node scripts/npm-audit-gate.mjs <package directory>` for `assets/admin/game`
and `desktop`. It is `npm audit` at the `high` level with one difference: an advisory in
`scripts/npm-audit-exceptions.json` does not fail the check until its `expires` date. Use an
exception only when no patched version exists. Each entry names one advisory id (`GHSA-…`), the
package, the date, and the reason. After the date the check fails again; then update the package
and remove the entry, or look at the advisory again and set a new date.

## Cargo build storage and iteration speed

Normal `cargo build`, `cargo run`, and `cargo test` use an incremental development profile with
line-table debug information for Akra and no debug information for dependencies. The test profile
inherits dev. Akra panic backtraces retain source filenames and line numbers; local variables and
function arguments are unavailable in a debugger, and dependency frames may lack source locations.
Optimization, debug assertions, overflow checks, and release settings keep Cargo's defaults.

For variable inspection or stepping into dependencies, opt into full debug information:

```text
cargo build --locked --profile debugging
cargo test --locked --profile debugging --no-run
```

The `debugging` profile restores debug information for both Akra and its dependencies. It builds in
`target/debugging/` (under `CARGO_TARGET_DIR` when set), so returning to the normal commands reuses
`target/debug/`. The first use compiles a separate set of artifacts and uses additional space;
enable it only when that debugging session needs it.

Keep the active lane's target directory between edits, tests, and clippy runs. Keep its toolchain,
feature selection, and `RUSTFLAGS` stable where possible: changing build conditions creates different
artifacts. Honor an existing `CARGO_TARGET_DIR`; do not force parallel worktrees into one shared
target because Cargo's build lock can serialize them and source-path-specific artifacts still
differ. CI retains its existing `CARGO_INCREMENTAL=0` setting for ephemeral runners; local development
keeps incremental compilation. CI target cache keys include the manifest, lockfile, and toolchain so
a profile change can save and reuse a new cache rather than repeatedly restoring an incompatible one.

Changing the default profile causes a one-time rebuild of affected artifacts; it does not delete
old artifacts or impose a disk quota. Do not put `cargo clean`, age-based eviction, or a cache-size
purge in build/test/startup hooks. Preserve active caches and use the existing merged-worktree
cleanup below after integration. Retire old targets explicitly when their lane or toolchain is no
longer needed; a full clean makes the next build cold.

When evaluating further storage changes, compare `cargo test --locked --no-run` on the same source,
toolchain, and feature set in separate measurement targets. Record target size and elapsed time for
the cold build, unchanged repeat, and a single-source incremental rebuild. Keep those measurement
targets separate from active development caches.

See Cargo's [build performance guide](https://doc.rust-lang.org/cargo/guide/build-performance.html)
and [profile reference](https://doc.rust-lang.org/cargo/reference/profiles.html).

## Worktree Lane

Read-only diagnosis, review, and planning use the current checkout. Create a dedicated worktree only
before the first tracked mutation, normally from the latest `origin/dev`:

```bash
git fetch origin
git worktree add ../codex-exec-loop-worktrees/docs-native-platform-reference \
  -b codex/docs-native-platform-reference origin/dev
```

Use one user-visible outcome, one branch, and one PR per worktree. Multiple small commits may belong
to that outcome; a commit is not itself a reason to create another PR. Inspect `git worktree list`,
local branches, and open PRs before choosing a lane. Codex-authored branches use
`codex/<outcome-name>`. Prefer disjoint file ownership and identify exact collision files when
overlap is intentional.

Install Node dependencies in each worktree (`cd desktop && npm ci`). Do not link `node_modules` to another
checkout: `npm ci` in `scripts/check_node_surfaces.sh` empties the linked folder in the other checkout.

The integration checkout follows `dev`. Feature worktrees start from `origin/dev`; do not branch
from another in-flight feature unless the dependency is explicit. `main` is an automatically
confirmed SHA pointer; `prerelease` accepts frozen promotion PRs. Neither is a feature-work base.

Common hotspots include the Gateway/kernel runtime and planning authoring/runtime
services, `docs/README.md`, and current product/architecture references. Re-check active lanes before
touching them.

## Agent Hooks

`scripts/agent/guard-tool-use.mjs` runs before each shell command and file edit of Claude Code
(`.claude/settings.json`) and Codex (`.codex/hooks.json`). It blocks a GitHub write from a `gh` login that is not
`git config --get akra.githubLogin`, a push to `main`, `prerelease`, or `dev` (also `git push --all` or `--mirror`),
and an edit of a generated file. It reads the branch in the checkout that `cd` or `git -C` names. Each block says how
to fix it. It prevents mistakes; it is not a security boundary. Codex runs a project hook only after
you approve it once with `/hooks`, and again after the file changes.

## GitHub Identity

This repository uses the repo-local `RefinedStone` delivery identity. Before the first remote write:

```text
git config --get akra.githubLogin
```

On POSIX, verify API writes with `bash scripts/gh-akra.sh auth write-status`. On Windows, use the
native `gh api user --jq .login` check when Git Bash cannot bridge the Windows credential helper.
Both results must match `RefinedStone` before a remote write.

On Windows the embedded GitHub helper can use a private Python installation. Extract the official
Windows embeddable package matching the Akra binary architecture into `%USERPROFILE%\.akra\tools\python` so
`python.exe` sits directly in that folder. Keep the default isolated module search path. Verify the package checksum before extraction.
Protect the entire installation, including DLLs, the library archive and the ._pth file.
Only the user, administrators and SYSTEM should have write access. The helper reads the profile location from Windows
and calls the checked interpreter directly without changing PATH. If the interpreter is absent, the
existing trusted system `python3` lookup still applies. The standalone shell script uses its own PATH.

Do not stop only because global `GITHUB_TOKEN`, connector identity, or `gh auth status` differs.
Check the repo-local login and credential helper first. Never print credential values.

Repository-scoped Git credentials are for `git push`; GitHub API writes accept explicit token
variables or trusted `gh auth token` through the wrapper. The removed legacy credential scan is
unsupported and fails closed. If the intended login, repository, and token identity cannot be
verified, do not write remotely.

## Review and Integration

The normal completed slice is:

```text
commit -> push -> small PR targeting dev -> review + Dev Gate -> squash/rebase merge -> cleanup
```

`dev` requires `Dev Gate`, resolved review conversations, and a pull request. A new push cancels
only that PR's old validation. Updating the base is required for actual conflicts or dependencies;
an unrelated dev advance does not force every open PR to restart.

After each merge, `Dev After-Merge` checks the latest dev head. Its diff starts at the last compatible
successful ancestor, so changes from cancelled runs remain in scope. `Post-Merge Gate` is the
complete gate for this intermediate validation tier. The existing application check context stays
compatible; it does not imply the full prerelease test matrix passed.

`Confirm Main` publishes the exact validated dev SHA. `main` receives no feature PRs, merge commits,
or full CI on push. Its dedicated environment deploy key can update main only while the independent
history and successful-check rules also pass. Ordinary development never force-pushes a permanent
branch.

Run `Promote Prerelease` to freeze a confirmed main source P together with prerelease base B into
a candidate C on `promote/*`. This fixed integration commit includes B so strict base checks remain
valid after earlier promotion merge commits. Its PR runs the complete Rust, platform, desktop and
Linux validator suites. Main itself still points at the exact verified dev SHA. Review the aggregate
change and use a merge commit to retain candidate ancestry. Moving dev/main does not update or
cancel an existing frozen candidate. The default branch remains `prerelease`; always specify
`--base dev` for a feature PR.

The repository currently has one human collaborator. Keep the existing zero independent-approval
count, require conversation resolution, and complete the review/response process before merge.
When an independent reviewer is added, raise `required_approving_review_count` in
`scripts/ci-branch-rules.json`. The prerelease administrator PR-only bypass is retained for explicit
operations such as the recorded initial migration; normal releases require `CI Gate`.

The full contract, retry procedures, security boundaries and migration record are in
[branch and CI strategy](ci-branch-strategy.md). GitHub rules are declared in
`scripts/ci-branch-rules.json`; administrators can inspect them with
`node scripts/configure-ci-branches.mjs` and apply them with `--apply`.

## Cleanup

After the branch is integrated, run from the integration checkout:

```bash
bash scripts/cleanup_merged_worktrees.sh --apply \
  --branch codex/docs-native-platform-reference
```

The helper removes only a clean, merged, non-root worktree. Without `--branch` or `--path` it checks every
worktree, and it also keeps a branch that has no commit of its own and a worktree that holds ignored files
other than build output, such as `.env` or `artifacts/`. It deletes the remote branch only when
the live remote tip equals the cleaned local tip or is merged into the base, and it leases the
delete on that tip. It prunes a worktree whose directory is gone before it deletes the branch, and
skips a locked one. Use `--force-dirty` only for one
explicit finished branch whose remaining churn is disposable. Never run this cleanup path for
`akra-agent/slot-*`; parallel runtime owns those worktrees, leases, and session details.
