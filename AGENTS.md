# Akra Agent Guide

Akra is a native-first Rust operator on `codex app-server`; the operator command is `akra`. One kernel per
repository owns conversation state and decisions (plan 18). The Gateway daemon hosts it; Desktop (`desktop/`,
Electron) and the CLI are its clients. The fullscreen TUI is retired.

## Map

| Need | Open |
| --- | --- |
| Shipped behavior, commands, and limits | [current product](docs/reference/current-product.md) |
| Layers, state authority, security boundaries | [architecture](docs/reference/architecture.md) |
| Repository map, code rules, tests, worktrees, GitHub delivery, cleanup | [development guide](docs/reference/development.md) |
| Branches and CI gates | [branch and CI strategy](docs/reference/ci-branch-strategy.md), [local validation](docs/reference/ci-local-validation.md) |
| Every other document | [documentation map](docs/README.md), [plan list](docs/plan/README.md) |
| Kernel direction and slice order | [plan 18](docs/plan/18-akra-kernel-architecture.md), [plan 19](docs/plan/19-akra-kernel-quality-goals.md) |
| Desktop and observe-and-offer | [plan 17](docs/plan/17-akra-desktop/README.md), [plan 20](docs/plan/20-akra-observe-and-offer.md) |
| Terminal CLI proof | [CLI launch contract](docs/validation/tui-r6-removal.md), [retired TUI paths](docs/validation/tui-r7-retired-paths.md), [method](docs/validation/terminal-ui-testing-methodology.md) |

Plans and competitor research are not implementation truth. Read their status line and evidence date.

## Local guides

- [`desktop/AGENTS.md`](desktop/AGENTS.md): Electron client rules and commands.
- [`docs/plan/AGENTS.md`](docs/plan/AGENTS.md): how to write a plan.

## Skills

Skills live in `.agents/skills/`; `.claude/skills/` links to them. Open a skill when its task starts.

- `akra-boundaries`: run the architecture boundary checks after moving code between layers or changing a public API.
- `akra-deliver`: commit, open the PR to `dev`, read and answer every review, merge, and clean up.
- `akra-gateway-probe`: check a change against a real Gateway and repository kernel without a model turn.

## Code

- Dependency direction is `adapter/inbound -> core or application -> domain`; `tests/architecture_boundaries.rs`
  enforces it. Define ports only for real outbound boundaries and keep mapping in adapters.
- What the user wants across repositories belongs to the Gateway ledger; running and checking it inside one
  repository belongs to that kernel ([plan 65](docs/plan/65-borrowed-context.md) §4.1; proposed, only the contract exists).
- Behavior goes into the kernel and application services. Kernel and core changes move the existing kernel one
  property at a time (plan 19) and keep the kernel simulation test (`src/kernel/kernel_host/simulation.rs`) green.
- Write explicit, Kotlin-readable Rust with small functions and consistent
  `Service` / `Port` / `Adapter` / `Request` / `Response` / `State` names.
- Unit tests live beside modules; integration and architecture gates live under `tests/`.
- Use official Codex interfaces first.

## Validate

- Run the tests related to the change first: the changed module (`cargo test --locked --lib <module::path>`),
  the boundary checks when layers, ownership, or public APIs move (skill `akra-boundaries`), and
  `node --test <file>` for a changed script. These tests use local fixtures and no production access: run them,
  fix failures caused by the change, and rerun them without asking.
- Run the full local gate (`node scripts/agent-plan.mjs --run`, which can select every test) or the broad scripts
  (`bash scripts/check_native_pr.sh`, `powershell -File scripts/check_native_pr.ps1 -Mode Full`) only when the user
  asks. `Dev Gate` checks every PR.
- Before each commit, run `git diff --check`, and `cargo fmt --all` when Rust changed (again after any scripted edit).
- Agent documents and skills: `node scripts/agent/check-agent-docs.mjs`. Desktop UI changes: `cd desktop && npm run e2e`.
- Validate app-server behavior without model turns (build, `initialize`, `thread/list`, `thread/start`, the fake
  Gateway, skill `akra-gateway-probe`). Send `turn/start` or `turn/steer` only after the user allows it.
- Check terminal CLI changes through the real binary with isolated settings and Gateway.

## Deliver

- Read-only diagnosis, review, and planning stay in the current checkout; they need no worktree or delivery.
- Before the first tracked mutation, inspect active work, fetch `origin/dev`, and create one dedicated worktree
  from it. One user-visible outcome uses one worktree, branch, and PR; keep commits small inside that PR.
- Unless the user asks to hold locally, finish with
  `commit -> push -> small PR(dev) -> review + Dev Gate -> squash/rebase merge -> cleanup`.
- Open each PR ready for review with its final Conventional Commit title. Do not use Draft or a `WIP` title in
  this repository, even when a global rule asks for them.
- Never push feature changes to `main` or `prerelease`; they move only through the automation in the
  [branch and CI strategy](docs/reference/ci-branch-strategy.md).
- GitHub writes use the repo-local `RefinedStone` identity described in the development guide. Never print
  credentials or stop only because a global token or account differs.
- After merge, run the cleanup helper from the integration checkout. Never use it for `akra-agent/slot-*`
  runtime worktrees.
- Write review feedback in Korean, except code blocks.

## This file

Keep it a map: at most 100 lines, one rule per line, and only rules that no check enforces. Shipped detail
belongs in `docs/reference/`; future work is marked as proposed.
