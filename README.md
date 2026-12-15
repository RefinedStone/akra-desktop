# Akra ADE

[한국어](docs/ko/README.md)

Akra ADE is a native Rust operator client for `codex app-server`. The Rust package and the release
binary are `akra-ade`, the operator command is `akra`, and the GitHub repository is
`RefinedStone/akra-desktop`. See [Naming](docs/reference/naming.md).

Akra ADE brings conversations, code review, task criteria, execution evidence, and delivery results
into one development workspace. Desktop is a source development build; the TUI, CLI, Admin,
Telegram, and automation adapters reuse the same application services. See
[product status and release boundaries](docs/reference/product-status.md) for the difference between
implemented paths, UI coverage, real OS verification, and published releases.

## Available Surfaces

| Surface | Current role |
| --- | --- |
| Native TUI | Ratatui/Crossterm alternate-screen fullscreen shell with an app-owned transcript viewport, sessions, planning, queue, review, activity, and parallel inspection |
| Gateway daemon | `akra-gateway` relays local clients to a Gateway-owned `codex app-server` and hosts the repository kernel |
| Akra Desktop | Electron client in `desktop/` over `akra-gateway`. Development build only: run it from source (`npm --prefix desktop ci`, then `npm --prefix desktop run dev`); no packaged release yet |
| Core runtime | Headless command/effect/completion/snapshot flow for startup, sessions, turns, streams, and post-turn evaluation |
| Planning | SQLite authority with staged planning artifacts under `.akra/planning/` |
| Parallel mode | Three guarded worktree slots, worker leases, official completion refresh, reviewed GitHub delivery, integration, and cleanup |
| CLI and automation | Planning health, queue/reset operations, structured planning mutation, and manual parallel distributor ticks |
| Admin and Telegram | Loopback Admin UI/API and allowlisted Telegram control plane over the same application services |
| Distribution | Native archives, npm platform packages, validation capture helpers, and tag-driven release workflows |

The exact operator contract is in [Current Product](docs/reference/current-product.md). Architecture
and state ownership are in [Runtime Architecture](docs/reference/architecture.md).

## Install

Prerequisites:

- an official Codex CLI available from a trusted absolute `PATH`
- `codex login` completed
- access to the target workspace
- on Linux, a working Codex sandbox helper (`bwrap` from the Codex installation or the system)

Install the published TUI/CLI package (this does not install Desktop):

```bash
npm install -g @refinedstone/akra
cd /path/to/workspace
akra
```

Build the checked-out source revision:

```bash
. "$HOME/.cargo/env"
cargo build --release
cargo run -- tui
```

For Desktop, follow the [source installation and Gateway start path](docs/reference/product-status.md#install-and-start-the-source-desktop).
The native packaging and release contract is in
[Native Packaging and Release](docs/plan/13-native-packaging-and-operator-runbook.md).

## Operator Quick Start

In this checkout, `akra` prints help. Start `akra tui` from your repository. Startup diagnostics run immediately; input
may be drafted while they finish, but submission waits for readiness.

Common shell commands:

| Command | Purpose |
| --- | --- |
| `:sessions` | search and resume Codex sessions |
| `:queue` / `:q` | inspect accepted and proposed work |
| `:planning` | stage or reopen planning authoring |
| `:directions` | maintain planning directions and idle policy |
| `:reviews` | inspect the review center |
| `:activity [diff\|output]` | inspect retained typed activity for the active turn |
| `:parallel` / `:pa` | enable or refresh the parallel board |
| `:parallel off` | stop local parallel automation without deleting worktrees |
| `:turns <positive\|infinite\|off>` | control single-session auto-follow |
| `:model`, `:think ...`, `:view`, `:language` | choose model, reasoning, transcript detail, and TUI language |
| `:doctor`, `:diag`, `:help` | inspect planning health, startup diagnostics, and command help |

Run `:help` for the complete in-shell registry. See
[Current Product](docs/reference/current-product.md) for keys, planning rules, recovery behavior,
and parallel delivery invariants.

## CLI

```text
akra doctor [workspace_dir]
akra status [workspace_dir]
akra queue [workspace_dir]
akra reset <queue|directions|all> [workspace_dir] [--confirm]
akra planning-tool <contract|run> [workspace_dir]
akra parallel-tick [workspace_dir]
akra admin [--port <port>]
akra telegram [options]
```

`planning-tool run` reads one JSON request from stdin. `admin` binds only to `127.0.0.1` and uses a
capability-backed login/CSRF boundary. Telegram requires a bot token and explicit chat allowlists;
group commands also require an allowed sender.

## State and Configuration

- Planning authority is stored below `${AKRA_HOME:-~/.akra}/projects/<project>/runtime/`.
- Git repositories are bound to an owner-private incarnation marker in the canonical Git common
  directory, so linked worktrees share authority while fresh clones remain isolated.
- `.akra/planning/` contains operator-authored details, prompts, staged drafts, and
  rejected-write evidence; it is not the task-authority database. `.akra/runtime/` holds private
  locks and logs and is not committed.
- Workspaces from before #2588 used `.codex-exec-loop/`. The process that takes the repository
  kernel lock moves `planning/`, `runtime/`, and `followups/` into `.akra/` and rewrites the stored
  paths once. Commit the moved files. If both directories hold the same entry, Akra stops and names
  both paths; keep one copy and start again.
- `AKRA_APP_SERVER_PROMPT_LOG=1` opts into bounded prompt/response diagnostics. Trace JSONL is a
  separate opt-in and remains body-redacted.
- GitHub writes require the configured login to match the API credential and repository target;
  verify with `bash scripts/gh-akra.sh auth write-status`.
- Task delivery evidence defaults to `parallel.evidence_mode = "observe"`, which records assessments.
  Explicit `enforce` holds publication until essential criteria have current host verification or an
  exact Human waiver. `GitDiffCheckV1` checks whitespace/conflict markers and can pass an empty diff;
  it does not prove a build or functional tests. See the [delivery evidence contract](docs/reference/task-delivery-evidence.md).

Security and persistence details belong in
[Runtime Architecture](docs/reference/architecture.md), not in duplicated command documentation.

## Development

Start small development PRs from `origin/dev` and target `dev`. Review and `Dev Gate` precede the
merge; after-merge validation confirms the exact successful SHA on `main`. Frozen promotion PRs to
`prerelease` run the full `CI Gate`. See the [branch and CI strategy](docs/reference/ci-branch-strategy.md).

For Rust or Node source changes, run the proportional local checks selected by the planner:

```bash
node scripts/agent-plan.mjs --run
git diff --check
```

Run `cargo fmt --all` before committing Rust changes. For documentation, workflow, or configuration
changes, use `git diff --check` and the applicable CI gate. Run the broad native/TUI validation only
when the planner requests it or the user asks:

```bash
bash scripts/check_native_pr.sh
```

Repository structure, architecture gates, worktree rules, and the GitHub delivery sequence are in
[Development Guide](docs/reference/development.md). Gemini-specific guidance delegates to the same
contract in [.gemini/styleguide.md](.gemini/styleguide.md).

## License

Akra ADE is source-available: the source code is public, but modification, redistribution, and
commercial use are strictly restricted. The [Akra ADE Source License](LICENSE) lets you
build and run unmodified copies for personal or business use and modify them for your own
non-commercial use. You may not distribute a modified version or use it commercially.
Redistribution needs written permission from akra dev studio. Third-party components keep their own
licenses; see [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES/README.md). Releases published before the
license was added keep their earlier terms. See [CONTRIBUTING.md](CONTRIBUTING.md) for issues and
permission requests.

## Documentation

- [Documentation map](docs/README.md)
- [Current product and operator contract](docs/reference/current-product.md)
- [Implementation, UI, verification, and release status](docs/reference/product-status.md)
- [Runtime architecture](docs/reference/architecture.md)
- [Development and delivery guide](docs/reference/development.md)
- [TUI visual contract](docs/design/07-tui-layered-architecture-and-aesthetic-contract.md)
- [Validation records and gates](docs/validation/README.md)
- [Competitive research](docs/competitive/README.md) ([한국어](docs/ko/competitive/README.md))

Current implementation references are compact and have Korean translations under `docs/ko/`.
Future plans are explicitly labeled, and competitive research keeps one current pinned brief per
product plus a compact Korean index.
