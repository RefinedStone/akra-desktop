# Akra ADE

[한국어](docs/ko/README.md)

Akra ADE is a native Rust operator client for `codex app-server`. The Rust package and the release
binary are `akra-ade`, the operator command is `akra`, and the GitHub repository is
`RefinedStone/akra-desktop`. See [Naming](docs/reference/naming.md).

Akra ADE brings conversations, code review, task criteria, execution evidence, and delivery results
into one development workspace. Desktop is a source development build; the CLI, Admin,
Telegram, and automation adapters reuse the same application services. See
[product status and release boundaries](docs/reference/product-status.md) for the difference between
implemented paths, UI coverage, real OS verification, and published releases.

## Available Surfaces

| Surface | Current role |
| --- | --- |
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

Install the published native package (this does not install Desktop):

```bash
npm install -g @refinedstone/akra
cd /path/to/workspace
akra --help
```

Build the checked-out source revision:

```bash
. "$HOME/.cargo/env"
cargo build --release
cargo run --bin akra -- --help
```

For Desktop, follow the [source installation and Gateway start path](docs/reference/product-status.md#install-and-start-the-source-desktop).
The native packaging and release contract is in
[Native Packaging and Release](docs/plan/13-native-packaging-and-operator-runbook.md).

## Operator Quick Start

In this checkout, `akra` and `akra --help` print usage and exit 0 without creating settings or
starting a Gateway. The fullscreen terminal command has been removed. `akra-gateway` with no
arguments starts the foreground daemon; use `akra gateway start --json` for background
start/reuse or `akra gateway stop --json` for guarded stop. Use
[Desktop](docs/reference/product-status.md#install-and-start-the-source-desktop) for interactive
work. For automation, inspect `akra describe --json`; for readable reports, use a command such as
`akra config path --human`. An already installed release may behave differently.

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
changes, use `git diff --check` and the applicable CI gate. Run the broad native validation only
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
- [Historical TUI visual contract](docs/design/07-tui-layered-architecture-and-aesthetic-contract.md)
- [Validation records and gates](docs/validation/README.md)
- [Competitive research](docs/competitive/README.md) ([한국어](docs/ko/competitive/README.md))

Current implementation references are compact and have Korean translations under `docs/ko/`.
Future plans are explicitly labeled, and competitive research keeps one current pinned brief per
product plus a compact Korean index.
