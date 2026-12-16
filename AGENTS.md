# Repository Agent Guide

## Fast Path

- Read-only diagnosis, review, and planning stay in the current checkout; they do not require a
  worktree or delivery.
- Before the first tracked mutation, inspect active work, fetch `origin/dev`, and create one
  dedicated worktree from it.
- One user-visible outcome uses one worktree, branch, and PR. Keep commits small inside that PR;
  do not create a PR for every commit.
- Local gate when Rust or Node source changed: in the worktree, run `node scripts/agent-plan.mjs --run`.
  Use `--explain` or `--json` for read-only planning. Execution recollects inputs and rejects a stale
  saved plan; see [local validation](docs/reference/ci-local-validation.md). For docs, CI workflow, or
  config-only changes, the gate is `git diff --check`, and the branch-specific gate decides the rest. `Dev Gate` checks small PRs; `CI Gate` is
  the full prerelease gate. Broad scripts run only when the planner prints them or the user asks.
- Before each commit, run `git diff --check`, and `cargo fmt --all` when Rust changed (again after
  any scripted edit).
- `desktop/` is in the planner's Node scope: `check_node_surfaces` runs its typecheck,
  unit tests, and build, and CI also runs `Desktop Screen Tests`. Run `cd desktop && npm run e2e`
  locally for UI changes.
- Open each PR ready for review with its final title (Conventional Commit style). Do not use Draft
  or a `WIP` placeholder title in this repository, even when a global rule asks for them.
- Unless the user asks to hold locally, finish reviewable changes with
  `commit -> push -> small PR(dev) -> review + Dev Gate -> squash/rebase merge -> cleanup`.
- Dev after-merge CI checks only the latest head and confirms its exact SHA on `main`. Never push
  feature changes to `main`. Freeze a confirmed main SHA through `Promote Prerelease`; its PR runs
  full `CI Gate` and merges with a merge commit into `prerelease`. See
  [the branch and CI contract](docs/reference/ci-branch-strategy.md).

## Product and Architecture

- Product: Akra, a native-first Rust operator on `codex app-server`; operator command: `akra`.
- Direction: one kernel per repository owns conversation state and decisions (plan 18). The Gateway
  daemon hosts it; Desktop (`desktop/`, Electron) and CLI are clients. Behavior goes into the kernel
  and application services. The fullscreen TUI is retired.
- Kernel and core changes move the existing kernel one property at a time (plan 19) and keep the
  kernel simulation test (`src/composition/kernel_host/simulation.rs`) green.
- Dependency direction is `adapter/inbound -> core or application -> domain`. Define ports only for
  real outbound boundaries and keep mapping in adapters.
- Primary layout: `src/{core,domain,application,adapter,composition}`, `desktop`, `schema`,
  `templates`, `assets`, `scripts`, `tests`, and `docs`.
- Write explicit, Kotlin-readable Rust with small functions and consistent
  `Service` / `Port` / `Adapter` / `Request` / `Response` / `State` names.

## Validation and Delivery

- Unit tests live beside modules; integration and architecture gates live under `tests/`.
- Broad POSIX/CI validation: `bash scripts/check_native_pr.sh`.
- Broad Windows validation: `powershell -File scripts/check_native_pr.ps1 -Mode Full`.
- Validate app-server behavior without model turns (build, `initialize`, `thread/list`,
  `thread/start`, the fake Gateway). Send `turn/start` or `turn/steer` only after the user allows it.
- Terminal CLI changes must be checked through the real binary with isolated settings and Gateway.
  See [the CLI launch contract](docs/validation/tui-r6-removal.md).
- New plans (`docs/plan/45-*` on) carry a `## 사용자 화면` section: `화면 없음: <reason>`, or a screen
  scenario under `desktop/scenarios/` with UI variants that a person picks (`고른 시안`, `고른 근거`) and a
  `### core 범위` table. `Dev Gate` fails until then ([screen scenarios](docs/reference/development.md#desktop-screen-scenarios)).
- Use official Codex interfaces first. Review feedback is written in Korean except code blocks.
- GitHub writes use the repo-local `RefinedStone` identity described in the development guide.
  Never print credentials or stop only because a global token/account differs.
- After merge, run the explicit cleanup helper from the integration checkout. Never use it for
  `akra-agent/slot-*` runtime worktrees.
- Keep this file compact. Shipped detail belongs in `docs/reference/`; future work must be marked as
  proposed.

## Open Only When Needed

- [`docs/agent/README.md`](./docs/agent/README.md)
- [`docs/reference/current-product.md`](./docs/reference/current-product.md)
- [`docs/reference/architecture.md`](./docs/reference/architecture.md)
- [`docs/reference/development.md`](./docs/reference/development.md)
- Kernel direction and slice order: [`docs/plan/18-akra-kernel-architecture.md`](./docs/plan/18-akra-kernel-architecture.md),
  [`docs/plan/19-akra-kernel-quality-goals.md`](./docs/plan/19-akra-kernel-quality-goals.md)
- Desktop and observe-and-offer: [`docs/plan/17-akra-desktop/`](./docs/plan/17-akra-desktop/),
  [`docs/plan/20-akra-observe-and-offer.md`](./docs/plan/20-akra-observe-and-offer.md)
- [Retired TUI migration and preserved paths](./docs/validation/tui-r7-retired-paths.md)
- [`docs/validation/terminal-ui-testing-methodology.md`](./docs/validation/terminal-ui-testing-methodology.md)
